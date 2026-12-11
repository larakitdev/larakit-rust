//! Built-in `{panel}/roles` management screen for database-backed roles and permissions.
use std::future::Future;
use std::sync::{Arc, OnceLock};

use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::routing::{Params, Router};
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

use crate::action::BoxFuture;
use crate::choice::{Choice, nothing};
use crate::form::{EDIT, checkbox_list};
use crate::hash::sha256_hex;
use crate::permission::{Gate, Permission, allows};
use crate::resource::{Screen, all, text_input};
use crate::roles::{
    Granted, Previewed, Role, RoleRow, delete_role_for_tenant, role_row, role_rows,
    save_role_for_tenant,
};
use crate::tenancy::tenant_id;
use crate::words::{say, say_with, word};

const PAGE_SIZE: usize = 25;
const SIZES: [usize; 3] = [PAGE_SIZE, 50, 100];
/// The most roles that one bulk delete names.
const BULK_NAMED: usize = 500;

type Allow = Arc<dyn Fn(&Request) -> bool + Send + Sync>;

/// Built-in management screen for database-backed [`Roles`](crate::Roles) and
/// [`Panel::permissions`](crate::Panel::permissions).
///
/// Nobody makes a role stronger than themselves: a permission the visitor doesn't have is left
/// out of what they save, and a role that allows something they may not do can only be looked at.
#[derive(Clone)]
pub struct RolesScreen {
    name: &'static str,
    label: &'static str,
    icon: &'static str,
    group: &'static str,
    allow: Option<Allow>,
    permissions: Arc<OnceLock<Vec<Permission>>>,
    supers: Arc<OnceLock<Vec<String>>>,
    gate: Arc<OnceLock<Gate>>,
}

impl Default for RolesScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl RolesScreen {
    /// Creates the built-in roles management screen at `{panel}/roles`.
    pub fn new() -> Self {
        Self {
            name: "roles",
            label: "Roles",
            icon: "shield",
            group: "",
            allow: None,
            permissions: Arc::default(),
            supers: Arc::default(),
            gate: Arc::default(),
        }
    }

    /// Sets the address of the screen (default `"roles"`).
    pub fn slug(mut self, slug: &'static str) -> Self {
        self.name = slug;
        self
    }

    /// Sets the menu label (default `"Roles"`).
    pub fn label(mut self, label: &'static str) -> Self {
        self.label = label;
        self
    }

    /// Sets the menu icon (default `"shield"`).
    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = icon;
        self
    }

    /// Puts the screen under a heading in the menu.
    pub fn group(mut self, group: &'static str) -> Self {
        self.group = group;
        self
    }

    /// Decides who may use the screen, on top of its permissions.
    pub fn allow(mut self, check: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Self {
        self.allow = Some(Arc::new(check));
        self
    }

    pub(crate) fn set_permissions(&self, perms: Vec<Permission>, supers: Vec<String>) {
        let _ = self.permissions.set(perms);
        let _ = self.supers.set(supers);
    }

    /// The super admins by id, who may do everything whatever their roles.
    pub(crate) fn super_ids(&self) -> &[String] {
        self.supers.get().map_or(&[], Vec::as_slice)
    }

    pub(crate) fn all_permissions(&self) -> &[Permission] {
        self.permissions.get().map_or(&[], Vec::as_slice)
    }

    fn allows(&self, request: &Request, permission: &str) -> bool {
        self.gate
            .get()
            .is_none_or(|gate| allows(gate, request, permission))
    }

    fn may(&self, request: &Request, action: &str) -> bool {
        self.visible(request) && self.allows(request, &format!("{}.{action}", self.name))
    }

    /// Whether the visitor may change roles, which the roles field needs too.
    pub(crate) fn can_update(&self, request: &Request) -> bool {
        self.may(request, "update")
    }

    fn known(&self, name: &str) -> bool {
        self.all_permissions().iter().any(|p| p.name == name)
    }

    /// Whether the visitor has every permission of a role, which they need to change it. A
    /// permission the panel no longer has opens nothing, so it doesn't count.
    pub(crate) fn holds_all(&self, request: &Request, names: &[String]) -> bool {
        names
            .iter()
            .all(|n| !self.known(n) || self.allows(request, n))
    }

    /// What the visitor may do with a role. A role that allows something the visitor may not do
    /// is only seen, so nobody gives more than they have.
    fn row_can(&self, request: &Request, name: &str, perms: &[String]) -> Value {
        let yours = self.holds_all(request, perms);
        let delete: Vec<&str> = if yours && self.may(request, "action.delete") {
            vec!["delete"]
        } else {
            Vec::new()
        };
        let mut can = json!({
            "update": yours && self.can_update(request),
            "actions": delete,
            "bulk": delete,
        });
        // The panel can be seen as a role the visitor fully has, but not from inside a preview.
        let previewing = request
            .extension::<Granted>()
            .is_some_and(|g| g.preview.is_some());
        if yours && !previewing {
            can["preview"] = json!(name);
        }
        can
    }

    /// Lets the visitor see the panel as a role: with that role's permissions, and nothing saved.
    /// It works only for someone who sees the screen and has every permission of the role, so
    /// nobody sees more than they may. Rules in code still apply.
    pub(crate) async fn preview(
        &self,
        request: &Request,
        name: &str,
    ) -> Result<Granted, laravel::Result<Response>> {
        if !self.visible(request) {
            return Err(Err(laravel::abort(403)));
        }
        let rows = role_rows(tenant_id(request)).await.map_err(Err)?;
        let Some(row) = rows.into_iter().find(|r| r.name == name) else {
            return Err(Err(laravel::abort(404)));
        };
        if !self.holds_all(request, &row.permissions) {
            return Err(Err(laravel::abort(403)));
        }
        let id = request.extension::<Granted>().and_then(|g| g.id.clone());
        Ok(Granted {
            all: false,
            names: Arc::new(row.permissions.into_iter().collect()),
            id,
            preview: Some(Previewed {
                role: row.name,
                label: row.label,
            }),
        })
    }

    fn cells(row: &RoleRow) -> Value {
        json!({
            "name": row.name,
            "label": row.label,
            "permissions_count": row.permissions.len(),
            "users_count": row.users,
        })
    }

    fn state(row: &RoleRow) -> (String, Value) {
        let values = json!({
            "name": row.name,
            "label": row.label,
            "permissions": row.permissions,
        });
        let raw = serde_json::to_vec(&values).unwrap_or_default();
        (sha256_hex(&raw), values)
    }

    async fn find(&self, request: &Request, id: &str) -> laravel::Result<RoleRow> {
        let id = id
            .parse::<i64>()
            .ok()
            .filter(|id| *id > 0)
            .ok_or_else(|| laravel::abort(404))?;
        role_row(tenant_id(request), id)
            .await?
            .ok_or_else(|| laravel::abort(404))
    }

    async fn index(&self, request: &Request) -> laravel::Result<Value> {
        let size = match all(request, "perPage").into_iter().next() {
            Some(text) if !text.is_empty() => SIZES
                .into_iter()
                .find(|n| n.to_string() == text)
                .ok_or_else(|| invalid("perPage", &say(request, "server.notSize")))?,
            _ => PAGE_SIZE,
        };
        let page = match all(request, "page").into_iter().next() {
            Some(text) if !text.is_empty() => text
                .parse::<usize>()
                .ok()
                .filter(|n| *n >= 1)
                .ok_or_else(|| invalid("page", &say(request, "server.notPage")))?,
            _ => 1,
        };
        let sort = all(request, "sort")
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_else(|| "name".into());
        let (key, desc) = sort
            .strip_prefix('-')
            .map_or((sort.as_str(), false), |k| (k, true));
        if key != "name" && key != "label" {
            return Err(invalid("sort", &say(request, "server.notSortable")));
        }
        let mut rows = role_rows(tenant_id(request)).await?;
        let search = all(request, "search")
            .into_iter()
            .next()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());
        if let Some(text) = search {
            rows.retain(|r| {
                r.name.to_lowercase().contains(&text) || r.label.to_lowercase().contains(&text)
            });
        }
        rows.sort_by(|a, b| {
            let order = if key == "label" {
                a.label.cmp(&b.label)
            } else {
                a.name.cmp(&b.name)
            };
            if desc { order.reverse() } else { order }
        });
        let total = rows.len();
        let last_page = total.div_ceil(size).max(1);
        let start = (page - 1).saturating_mul(size).min(total);
        let end = start.saturating_add(size).min(total);
        let data: Vec<Value> = rows[start..end]
            .iter()
            .map(|r| {
                json!({
                    "id": r.id.to_string(),
                    "cells": Self::cells(r),
                    "can": self.row_can(request, &r.name, &r.permissions),
                })
            })
            .collect();
        Ok(json!({ "data": data, "total": total, "page": page, "lastPage": last_page }))
    }

    async fn show(&self, request: &Request, id: &str) -> laravel::Result<Value> {
        let row = self.find(request, id).await?;
        let (version, values) = Self::state(&row);
        Ok(json!({
            "id": row.id.to_string(),
            "version": version,
            "values": values,
            "cells": Self::cells(&row),
            "can": self.row_can(request, &row.name, &row.permissions),
            // How many people a change to the role reaches, said before it is saved.
            "affects": row.users,
        }))
    }

    /// Checks the permissions sent for a role. Those the visitor doesn't have are left out, so
    /// nobody makes a role stronger than themselves.
    fn permissions_sent(&self, request: &Request, sent: &[String]) -> laravel::Result<Vec<String>> {
        let mut out: Vec<String> = Vec::with_capacity(sent.len());
        for p in sent {
            if !self.known(p) {
                let message = say_with(request, "roles.unknownPermission", &[("name", p.clone())]);
                return Err(invalid("permissions", &message));
            }
            if !out.contains(p) && self.allows(request, p) {
                out.push(p.clone());
            }
        }
        Ok(out)
    }

    async fn store(&self, request: Request) -> laravel::Result<Response> {
        if !self.may(&request, "create") {
            return Err(laravel::abort(403));
        }
        let body: RoleBody = request.validate().await?;
        let name = body.name.unwrap_or_default().trim().to_owned();
        if name.is_empty() {
            return Err(invalid("name", &say(&request, "roles.needsName")));
        }
        let label = body.label.unwrap_or_default().trim().to_owned();
        if label.is_empty() {
            return Err(invalid("label", &say(&request, "roles.needsLabel")));
        }
        let permissions = self.permissions_sent(&request, &body.permissions.unwrap_or_default())?;
        let tenant = tenant_id(&request);
        let rows = role_rows(tenant).await?;
        if rows.iter().any(|r| r.name == name) {
            return Err(invalid("name", &say(&request, "roles.nameTaken")));
        }
        let role = Role {
            name: name.clone(),
            label,
            permissions,
        };
        save_role_for_tenant(tenant, &role).await?;
        let id = role_rows(tenant)
            .await?
            .into_iter()
            .find(|r| r.name == name)
            .map(|r| r.id.to_string())
            .unwrap_or_default();
        Ok(Json(json!({ "id": id })).into_response().with_status(201))
    }

    async fn update(&self, id: &str, request: Request) -> laravel::Result<Response> {
        if !self.can_update(&request) {
            return Err(laravel::abort(403));
        }
        let row = self.find(&request, id).await?;
        if !self.holds_all(&request, &row.permissions) {
            return Err(laravel::abort(403));
        }
        let Some(had) = request
            .header("x-larakit-version")
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
        else {
            return Err(laravel::abort(428));
        };
        let (now, values) = Self::state(&row);
        if now != had {
            let body = json!({ "message": say(&request, "server.changed"), "version": now, "values": values });
            return Ok(Json(body).into_response().with_status(409));
        }
        let body: RoleBody = request.validate().await?;
        let label = body.label.unwrap_or_default().trim().to_owned();
        if label.is_empty() {
            return Err(invalid("label", &say(&request, "roles.needsLabel")));
        }
        let permissions = self.permissions_sent(&request, &body.permissions.unwrap_or_default())?;
        let role = Role {
            name: row.name,
            label,
            permissions,
        };
        save_role_for_tenant(tenant_id(&request), &role).await?;
        Ok(Json(json!({ "id": row.id.to_string() })).into_response())
    }

    async fn act(&self, request: &Request, id: &str, action: &str) -> laravel::Result<Value> {
        if action != "delete" {
            return Err(laravel::abort(404));
        }
        if !self.may(request, "action.delete") {
            return Err(laravel::abort(403));
        }
        let row = self.find(request, id).await?;
        if !self.holds_all(request, &row.permissions) {
            return Err(laravel::abort(403));
        }
        delete_role_for_tenant(tenant_id(request), &row.name).await?;
        Ok(json!({ "message": say(request, "server.deleted") }))
    }

    async fn bulk(&self, request: Request, action: &str) -> laravel::Result<Value> {
        if action != "delete" {
            return Err(laravel::abort(404));
        }
        if !self.may(&request, "action.delete") {
            return Err(laravel::abort(403));
        }
        let chosen: BulkBody = request.validate().await?;
        let ids = chosen.ids.unwrap_or_default();
        if ids.is_empty() {
            return Err(invalid("ids", &say(&request, "server.chooseRecord")));
        }
        if ids.len() > BULK_NAMED {
            return Err(invalid("ids", &say(&request, "server.chooseAtMost")));
        }
        let tenant = tenant_id(&request);
        let mut deleted = 0usize;
        for row in role_rows(tenant).await? {
            // A role that allows more than the visitor may do stays.
            if ids.contains(&row.id.to_string()) && self.holds_all(&request, &row.permissions) {
                delete_role_for_tenant(tenant, &row.name).await?;
                deleted += 1;
            }
        }
        let message = say_with(
            &request,
            "server.deletedCount",
            &[("count", deleted.to_string())],
        );
        Ok(json!({ "message": message }))
    }
}

#[laravel::input]
#[validate(anyone)]
struct RoleBody {
    name: Option<String>,
    label: Option<String>,
    permissions: Option<Vec<String>>,
}

#[laravel::input]
#[validate(anyone)]
struct BulkBody {
    ids: Option<Vec<String>>,
}

fn invalid(field: &str, message: &str) -> laravel::Error {
    InvalidInput::new().with(field, message).into()
}

impl Screen for RolesScreen {
    fn name(&self) -> &'static str {
        self.name
    }

    fn menu_group(&self) -> &'static str {
        self.group
    }

    fn check(&self) -> Result<(), String> {
        if self.label.is_empty() {
            return Err(format!(
                "larakit: roles screen {:?} needs a label",
                self.name
            ));
        }
        Ok(())
    }

    fn types(&self) -> Vec<(&'static str, &'static str)> {
        vec![
            ("column", "text"),
            ("column", "badge"),
            ("field", "text"),
            ("field", "checkboxes"),
        ]
    }

    fn icons(&self) -> Vec<&'static str> {
        vec![self.icon, "trash"]
    }

    fn define(&self, request: &Request) -> Value {
        let choices: Vec<Choice> = self
            .all_permissions()
            .iter()
            .map(|p| {
                Choice::new(p.name.clone(), word(request, &p.label))
                    .group(word(request, &p.group))
                    .description(p.name.clone())
            })
            .collect();
        let fields = vec![
            text_input("name", "", nothing::<()>)
                .required()
                .disabled_on(EDIT)
                .define(request),
            text_input("label", "", nothing::<()>)
                .required()
                .define(request),
            checkbox_list("permissions", "", &[], nothing::<()>)
                .choices(choices)
                .searchable()
                .select_all()
                .confirm_changes()
                .columns(2)
                .define(request),
        ];
        let labels = [
            say(request, "roles.key"),
            say(request, "roles.name"),
            say(request, "roles.permissions"),
        ];
        let fields: Vec<Value> = fields
            .into_iter()
            .zip(labels)
            .map(|(mut f, label)| {
                f["label"] = label.into();
                f
            })
            .collect();
        let items: Vec<Value> = fields
            .iter()
            .map(|f| json!({ "field": f["key"] }))
            .collect();
        let delete = json!({
            "name": "delete",
            "label": word(request, "Delete"),
            "confirm": word(request, "Delete this record? This can't be undone."),
            "danger": true,
            "icon": "trash",
        });
        let deletes = if self.may(request, "action.delete") {
            vec![delete]
        } else {
            Vec::new()
        };
        json!({
            "name": self.name,
            "label": word(request, self.label),
            "icon": self.icon,
            "group": self.group,
            "canCreate": self.may(request, "create"),
            "view": false,
            "columns": [
                { "key": "name", "label": say(request, "roles.key"), "type": "text", "sortable": true, "searchable": true },
                { "key": "label", "label": say(request, "roles.name"), "type": "text", "sortable": true, "searchable": true },
                { "key": "permissions_count", "label": say(request, "roles.permissions"), "type": "badge", "sortable": false, "searchable": false },
                { "key": "users_count", "label": say(request, "roles.people"), "type": "text", "sortable": false, "searchable": false },
            ],
            "fields": fields,
            "form": { "fields": fields, "items": items, "columns": 1 },
            "actions": deletes,
            "headerActions": [],
            "bulk": deletes,
            "filters": [],
            "sort": "name",
            "perPage": PAGE_SIZE,
            "perPages": SIZES,
            "table": { "empty": say(request, "roles.none") },
        })
    }

    fn visible(&self, request: &Request) -> bool {
        self.allows(request, &format!("{}.view", self.name))
            && self.allow.as_ref().is_none_or(|allow| allow(request))
    }

    fn bind(&self, gate: Gate) {
        let _ = self.gate.set(gate);
    }

    fn permissions(&self) -> Vec<Permission> {
        vec![
            Permission::new(format!("{}.view", self.name), "View", self.label),
            Permission::new(format!("{}.create", self.name), "Create", self.label),
            Permission::new(format!("{}.update", self.name), "Update", self.label),
            Permission::new(format!("{}.action.delete", self.name), "Delete", self.label),
        ]
    }

    fn pages(
        self: Arc<Self>,
        route: &mut Router,
        prefix: &str,
        panel: crate::inertia_pages::Definition,
    ) {
        crate::inertia_pages::page_routes(self, route, prefix, panel);
    }

    fn routes(self: Arc<Self>, route: &mut Router, prefix: &str) {
        let base = format!("{prefix}/api/{}", self.name);
        // Every address of the screen is for those who may see it.
        fn seen(s: &RolesScreen, request: &Request) -> laravel::Result<()> {
            if s.visible(request) {
                Ok(())
            } else {
                Err(laravel::abort(403))
            }
        }

        let s = self.clone();
        route.get(&base, move |req: Request| {
            let s = s.clone();
            Box::pin(async move {
                seen(&s, &req)?;
                s.index(&req).await.map(Json)
            }) as BoxFuture<laravel::Result<Json<Value>>>
        });

        let s = self.clone();
        route.post(&base, move |req: Request| {
            let s = s.clone();
            Box::pin(async move {
                seen(&s, &req)?;
                s.store(req).await
            }) as BoxFuture<laravel::Result<Response>>
        });

        let s = self.clone();
        route.post(
            &format!("{base}/bulk/{{action}}"),
            move |Params(action): Params<String>, req: Request| {
                let s = s.clone();
                Box::pin(async move {
                    seen(&s, &req)?;
                    s.bulk(req, &action).await.map(Json)
                }) as BoxFuture<laravel::Result<Json<Value>>>
            },
        );

        let s = self.clone();
        route.get(
            &format!("{base}/{{id}}"),
            move |Params(id): Params<String>, req: Request| {
                let s = s.clone();
                Box::pin(async move {
                    seen(&s, &req)?;
                    s.show(&req, &id).await.map(Json)
                }) as BoxFuture<laravel::Result<Json<Value>>>
            },
        );

        let s = self.clone();
        route.put(
            &format!("{base}/{{id}}"),
            move |Params(id): Params<String>, req: Request| {
                let s = s.clone();
                Box::pin(async move {
                    seen(&s, &req)?;
                    s.update(&id, req).await
                }) as BoxFuture<laravel::Result<Response>>
            },
        );

        let s = self;
        route.post(
            &format!("{base}/{{id}}/actions/{{action}}"),
            move |Params((id, action)): Params<(String, String)>, req: Request| {
                let s = s.clone();
                Box::pin(async move {
                    seen(&s, &req)?;
                    s.act(&req, &id, &action).await.map(Json)
                }) as BoxFuture<laravel::Result<Json<Value>>>
            },
        );
    }

    fn lookup<'a>(
        &'a self,
        _request: &'a Request,
        _text: &'a str,
    ) -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<Option<Value>>> + Send + 'a>> {
        Box::pin(async { Ok(None) })
    }

    fn badge<'a>(
        &'a self,
        _request: &'a Request,
    ) -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<u64>> + Send + 'a>> {
        Box::pin(async { Ok(0) })
    }
}

impl crate::inertia_pages::ListScreen for RolesScreen {
    fn key(&self) -> &'static str {
        self.name
    }
    fn seen(&self, request: &Request) -> laravel::Result<()> {
        match self.visible(request) {
            true => Ok(()),
            false => Err(laravel::abort(403)),
        }
    }
    fn describe(&self, request: &Request) -> Value {
        Screen::define(self, request)
    }
    fn list<'a>(
        &'a self,
        request: &'a Request,
    ) -> crate::inertia_pages::Fut<'a, laravel::Result<Value>> {
        Box::pin(self.index(request))
    }
    fn acts(&self) -> bool {
        true
    }
    fn act(
        &self,
        request: Request,
        id: String,
        action: String,
    ) -> crate::inertia_pages::Fut<'_, laravel::Result<String>> {
        Box::pin(async move {
            let said = RolesScreen::act(self, &request, &id, &action).await?;
            Ok(said["message"].as_str().unwrap_or_default().to_owned())
        })
    }
    fn forms(&self) -> bool {
        true
    }
    fn may_create(&self, request: &Request) -> bool {
        self.may(request, "create")
    }
    fn record<'a>(
        &'a self,
        request: &'a Request,
        id: &'a str,
    ) -> crate::inertia_pages::Fut<'a, laravel::Result<Value>> {
        Box::pin(self.show(request, id))
    }
    fn create(&self, request: Request) -> crate::inertia_pages::Fut<'_, laravel::Result<Response>> {
        Box::pin(self.store(request))
    }
    fn update(
        &self,
        id: String,
        request: Request,
    ) -> crate::inertia_pages::Fut<'_, laravel::Result<Response>> {
        Box::pin(async move { RolesScreen::update(self, &id, request).await })
    }
}
