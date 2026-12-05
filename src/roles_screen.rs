//! Built-in `#/roles` management screen for database-backed roles and permissions.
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
    Role, delete_role_for_tenant, get_role_for_tenant, list_roles, save_role_for_tenant,
};
use crate::tenancy::{TenancyEnabled, tenant_id};

const PAGE_SIZE: usize = 25;
const MAX_PAGE_SIZE: usize = 500;

/// Built-in management screen for database-backed [`Roles`](crate::Roles) and
/// [`Panel::permissions`](crate::Panel::permissions).
#[derive(Clone)]
pub struct RolesScreen {
    name: &'static str,
    label: &'static str,
    icon: &'static str,
    group: &'static str,
    permissions: Arc<OnceLock<Vec<Permission>>>,
    gate: Arc<OnceLock<Gate>>,
}

impl Default for RolesScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl RolesScreen {
    /// Creates the built-in roles management screen at `#/roles`.
    pub fn new() -> Self {
        Self {
            name: "roles",
            label: "Roles",
            icon: "shield",
            group: "",
            permissions: Arc::default(),
            gate: Arc::default(),
        }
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

    pub(crate) fn set_permissions(&self, perms: Vec<Permission>) {
        let _ = self.permissions.set(perms);
    }

    fn all_permissions(&self) -> &[Permission] {
        self.permissions.get().map_or(&[], Vec::as_slice)
    }

    fn allows(&self, request: &Request, action: &str) -> bool {
        let perm = format!("{}.{action}", self.name);
        self.gate
            .get()
            .is_none_or(|gate| allows(gate, request, &perm))
    }

    fn missing_tenant(&self, request: &Request) -> bool {
        request.extension::<TenancyEnabled>().is_some() && tenant_id(request).is_none()
    }

    fn active_tenant<'a>(&self, request: &'a Request) -> Option<&'a str> {
        tenant_id(request)
    }

    fn role_values(role: &Role) -> (String, Value) {
        let values = json!({
            "name": role.name,
            "label": role.label,
            "permissions": role.permissions,
        });
        let raw = serde_json::to_vec(&values).unwrap_or_default();
        (sha256_hex(&raw), values)
    }

    fn can_row(&self, request: &Request) -> Value {
        let can_update = self.allows(request, "update");
        let can_delete = self.allows(request, "action.delete");
        let actions: Vec<&str> = if can_delete { vec!["delete"] } else { vec![] };
        let bulk: Vec<&str> = if can_delete { vec!["delete"] } else { vec![] };
        json!({
            "update": can_update,
            "actions": actions,
            "bulk": bulk,
        })
    }

    async fn index(&self, request: &Request) -> laravel::Result<Value> {
        if !self.allows(request, "view") {
            return Err(laravel::abort(403));
        }
        let mut roles = if self.missing_tenant(request) {
            Vec::new()
        } else {
            list_roles(self.active_tenant(request)).await?
        };
        let search = all(request, "search")
            .into_iter()
            .find(|s| !s.is_empty())
            .map(|s| s.trim().to_lowercase());
        if let Some(needle) = search {
            roles.retain(|r| {
                r.name.to_lowercase().contains(&needle) || r.label.to_lowercase().contains(&needle)
            });
        }
        let sort = all(request, "sort")
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_else(|| "name".into());
        let desc = sort.starts_with('-');
        let sort_key = sort.trim_start_matches('-');
        roles.sort_by(|a, b| {
            let ord = match sort_key {
                "label" => a.label.cmp(&b.label).then_with(|| a.name.cmp(&b.name)),
                _ => a.name.cmp(&b.name),
            };
            if desc { ord.reverse() } else { ord }
        });

        let per_page = all(request, "perPage")
            .into_iter()
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|n| (1..=MAX_PAGE_SIZE).contains(n))
            .unwrap_or(PAGE_SIZE);
        let page = all(request, "page")
            .into_iter()
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|n| *n >= 1)
            .unwrap_or(1);

        let total = roles.len();
        let last_page = total.div_ceil(per_page).max(1);
        let start = (page - 1).saturating_mul(per_page).min(total);
        let end = start.saturating_add(per_page).min(total);
        let can = self.can_row(request);
        let data: Vec<Value> = roles[start..end]
            .iter()
            .map(|r| {
                json!({
                    "id": r.name,
                    "cells": {
                        "name": r.name,
                        "label": r.label,
                        "permissions": r.permissions,
                    },
                    "can": can,
                })
            })
            .collect();

        Ok(json!({
            "data": data,
            "total": total,
            "page": page,
            "lastPage": last_page,
        }))
    }

    async fn list_permissions(&self, request: &Request) -> laravel::Result<Value> {
        if !self.allows(request, "view") {
            return Err(laravel::abort(403));
        }
        Ok(json!({ "permissions": self.all_permissions() }))
    }

    async fn show(&self, request: &Request, name: &str) -> laravel::Result<Value> {
        if !self.allows(request, "view") {
            return Err(laravel::abort(403));
        }
        if self.missing_tenant(request) {
            return Err(laravel::abort(404));
        }
        let Some(role) = get_role_for_tenant(self.active_tenant(request), name).await? else {
            return Err(laravel::abort(404));
        };
        let (version, values) = Self::role_values(&role);
        Ok(json!({
            "id": role.name,
            "version": version,
            "values": values,
            "cells": values,
            "can": self.can_row(request),
        }))
    }

    async fn store(&self, request: Request) -> laravel::Result<Response> {
        if !self.allows(&request, "create") || self.missing_tenant(&request) {
            return Err(laravel::abort(403));
        }
        let body: RoleBody = request.validate().await?;
        let name = body.name.unwrap_or_default().trim().to_owned();
        if name.is_empty() {
            return Err(InvalidInput::new()
                .with("name", "A role needs a name.")
                .into());
        }
        let tenant = self.active_tenant(&request).map(str::to_owned);
        if get_role_for_tenant(tenant.as_deref(), &name)
            .await?
            .is_some()
        {
            return Err(InvalidInput::new()
                .with("name", "A role with this name already exists.")
                .into());
        }
        let label = body
            .label
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| name.clone());
        let permissions = clean_permissions(body.permissions);
        let role = Role {
            name: name.clone(),
            label,
            permissions,
        };
        save_role_for_tenant(tenant.as_deref(), &role).await?;
        Ok(Json(json!({ "id": name }))
            .into_response()
            .with_status(201))
    }

    async fn update(&self, name: &str, request: Request) -> laravel::Result<Response> {
        if !self.allows(&request, "update") {
            return Err(laravel::abort(403));
        }
        if self.missing_tenant(&request) {
            return Err(laravel::abort(404));
        }
        let tenant = self.active_tenant(&request).map(str::to_owned);
        let Some(existing) = get_role_for_tenant(tenant.as_deref(), name).await? else {
            return Err(laravel::abort(404));
        };
        if let Some(had) = request
            .header("x-larakit-version")
            .filter(|v| !v.is_empty())
        {
            let (now, values) = Self::role_values(&existing);
            if now != had {
                let body = json!({
                    "message": "Someone else changed this record.",
                    "version": now,
                    "values": values,
                });
                return Ok(Json(body).into_response().with_status(409));
            }
        }
        let body: RoleBody = request.validate().await?;
        let label = match body.label {
            Some(l) => {
                let trimmed = l.trim().to_owned();
                if trimmed.is_empty() {
                    return Err(InvalidInput::new()
                        .with("label", "A role needs a label.")
                        .into());
                }
                trimmed
            }
            None => existing.label,
        };
        let permissions = match body.permissions {
            Some(perms) => clean_permissions(Some(perms)),
            None => existing.permissions,
        };
        let updated = Role {
            name: existing.name.clone(),
            label,
            permissions,
        };
        save_role_for_tenant(tenant.as_deref(), &updated).await?;
        Ok(Json(json!({ "id": updated.name })).into_response())
    }

    async fn delete_one(&self, request: &Request, name: &str) -> laravel::Result<Value> {
        if !self.allows(request, "action.delete") {
            return Err(laravel::abort(403));
        }
        if self.missing_tenant(request) {
            return Err(laravel::abort(404));
        }
        let tenant = self.active_tenant(request);
        if get_role_for_tenant(tenant, name).await?.is_none() {
            return Err(laravel::abort(404));
        }
        delete_role_for_tenant(tenant, name).await?;
        Ok(json!({ "message": "Deleted." }))
    }

    async fn bulk_delete(&self, request: Request) -> laravel::Result<Value> {
        if !self.allows(&request, "action.delete") {
            return Err(laravel::abort(403));
        }
        if self.missing_tenant(&request) {
            return Err(laravel::abort(404));
        }
        let chosen: BulkDeleteBody = request.validate().await?;
        let tenant = self.active_tenant(&request).map(str::to_owned);
        let ids: Vec<String> = if chosen.all.unwrap_or(false) {
            list_roles(tenant.as_deref())
                .await?
                .into_iter()
                .map(|r| r.name)
                .collect()
        } else {
            let ids = chosen.ids.unwrap_or_default();
            if ids.is_empty() {
                return Err(InvalidInput::new().with("ids", "Choose a record.").into());
            }
            ids
        };
        let mut done = 0usize;
        for id in ids {
            if get_role_for_tenant(tenant.as_deref(), &id).await?.is_some() {
                delete_role_for_tenant(tenant.as_deref(), &id).await?;
                done += 1;
            }
        }
        Ok(json!({
            "message": format!("{done} deleted."),
            "done": done,
            "skipped": 0,
        }))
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
struct BulkDeleteBody {
    ids: Option<Vec<String>>,
    all: Option<bool>,
}

fn clean_permissions(perms: Option<Vec<String>>) -> Vec<String> {
    let mut out = Vec::new();
    for p in perms.unwrap_or_default() {
        let trimmed = p.trim();
        if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

impl Screen for RolesScreen {
    fn name(&self) -> &'static str {
        self.name
    }

    fn check(&self) -> Result<(), String> {
        if self.label.is_empty() {
            return Err("larakit: roles screen needs a label".into());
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
                Choice::new(p.name.clone(), format!("{}: {}", p.group, p.label))
                    .group(p.group.clone())
                    .description(p.name.clone())
            })
            .collect();
        let fields = vec![
            text_input("name", "Name", nothing::<()>)
                .required()
                .disabled_on(EDIT)
                .define(request),
            text_input("label", "Label", nothing::<()>)
                .required()
                .define(request),
            checkbox_list("permissions", "Permissions", &[], nothing::<()>)
                .choices(choices)
                .define(request),
        ];
        let can_delete = self.allows(request, "action.delete");
        let actions = if can_delete {
            vec![json!({
                "name": "delete",
                "label": "Delete",
                "confirm": "Delete this role? This can't be undone.",
                "danger": true,
                "icon": "trash",
            })]
        } else {
            Vec::new()
        };
        let bulk = if can_delete {
            vec![json!({
                "name": "delete",
                "label": "Delete",
                "confirm": "Delete the chosen roles? This can't be undone.",
                "danger": true,
                "icon": "trash",
            })]
        } else {
            Vec::new()
        };
        json!({
            "name": self.name,
            "label": self.label,
            "icon": self.icon,
            "group": self.group,
            "canCreate": self.allows(request, "create") && !self.missing_tenant(request),
            "view": false,
            "columns": [
                { "key": "name", "label": "Name", "type": "text", "sortable": true, "searchable": true },
                { "key": "label", "label": "Label", "type": "text", "sortable": true, "searchable": true },
                { "key": "permissions", "label": "Permissions", "type": "badge", "sortable": false, "searchable": false },
            ],
            "fields": fields,
            "form": {
                "items": [
                    { "field": "name" },
                    { "field": "label" },
                    { "field": "permissions" },
                ]
            },
            "actions": actions,
            "headerActions": [],
            "bulk": bulk,
            "filters": [],
            "sort": "name",
            "perPage": PAGE_SIZE,
            "perPages": [25, 50, 100],
            "table": {},
        })
    }

    fn visible(&self, request: &Request) -> bool {
        self.allows(request, "view")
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

    fn routes(self: Arc<Self>, route: &mut Router, prefix: &str) {
        let base = format!("{prefix}/api/{}", self.name);

        let s = self.clone();
        route.get(&base, move |req: Request| {
            let s = s.clone();
            Box::pin(async move { s.index(&req).await.map(Json) })
                as BoxFuture<laravel::Result<Json<Value>>>
        });

        let s = self.clone();
        route.get(&format!("{base}/permissions"), move |req: Request| {
            let s = s.clone();
            Box::pin(async move { s.list_permissions(&req).await.map(Json) })
                as BoxFuture<laravel::Result<Json<Value>>>
        });

        let s = self.clone();
        route.post(&base, move |req: Request| {
            let s = s.clone();
            Box::pin(async move { s.store(req).await }) as BoxFuture<laravel::Result<Response>>
        });

        let s = self.clone();
        route.post(&format!("{base}/bulk/delete"), move |req: Request| {
            let s = s.clone();
            Box::pin(async move { s.bulk_delete(req).await.map(Json) })
                as BoxFuture<laravel::Result<Json<Value>>>
        });

        let s = self.clone();
        route.get(
            &format!("{base}/{{id}}"),
            move |Params(id): Params<String>, req: Request| {
                let s = s.clone();
                Box::pin(async move { s.show(&req, &id).await.map(Json) })
                    as BoxFuture<laravel::Result<Json<Value>>>
            },
        );

        let s = self.clone();
        route.put(
            &format!("{base}/{{id}}"),
            move |Params(id): Params<String>, req: Request| {
                let s = s.clone();
                Box::pin(async move { s.update(&id, req).await })
                    as BoxFuture<laravel::Result<Response>>
            },
        );

        let s = self.clone();
        route.delete(
            &format!("{base}/{{id}}"),
            move |Params(id): Params<String>, req: Request| {
                let s = s.clone();
                Box::pin(async move { s.delete_one(&req, &id).await.map(Json) })
                    as BoxFuture<laravel::Result<Json<Value>>>
            },
        );

        let s = self;
        route.post(
            &format!("{base}/{{id}}/actions/delete"),
            move |Params(id): Params<String>, req: Request| {
                let s = s.clone();
                Box::pin(async move { s.delete_one(&req, &id).await.map(Json) })
                    as BoxFuture<laravel::Result<Json<Value>>>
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
