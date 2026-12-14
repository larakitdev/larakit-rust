use std::future::Future;
use std::sync::{Arc, OnceLock};

use laravel::http::{Download, IntoResponse, Json, Request, Response};
use laravel::routing::{Params, Router};
use laravel::stream::stream;
use laravel::validation::InvalidInput;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::action::{Action, BoxFuture, run_action};
use crate::column::cells;
use crate::permission::{Gate, Permission, allows, twice};
use crate::resource::{
    Column, GroupBy, Screen, Tab, all, compute_memory_summaries, csv_line, csv_value,
    export_columns, format_export_cell, text,
};

const PAGE_SIZE: u64 = 25;
const MAX_PAGE_SIZE: u64 = 500;
const BULK_NAMED: usize = 500;
const FOUND: usize = 5;

fn fold_lower(text: &str) -> String {
    crate::resource::fold_turkish(text).to_lowercase()
}

fn dig_value<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return Some(v);
    }
    let parts: Vec<&str> = path.split('.').collect();
    (1..=parts.len()).rev().find_map(|n| {
        let (key, rest) = (parts[..n].join("."), parts[n..].join("."));
        let child = match v {
            Value::Object(o) => o.get(&key),
            Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
            _ => None,
        }?;
        dig_value(child, &rest)
    })
}

/// Creates a text [`Column`] that reads `key` (supports dotted paths) from any `Serialize` row.
pub fn json_column<R: Serialize>(key: &'static str, label: &'static str) -> Column<R> {
    text(key, label, move |r: &R| {
        serde_json::to_value(r)
            .ok()
            .and_then(|v| dig_value(&v, key).cloned())
            .unwrap_or(Value::Null)
    })
}

/// Loader functions accepted by [`DataResource::new`].
pub trait LoadData<R, Args>: Send + Sync + 'static {
    fn call(&self, request: &Request) -> BoxFuture<laravel::Result<Vec<R>>>;
}

impl<R, F, Fut> LoadData<R, ()> for F
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<Vec<R>>> + Send + 'static,
{
    fn call(&self, _request: &Request) -> BoxFuture<laravel::Result<Vec<R>>> {
        Box::pin(self())
    }
}

impl<R, F, Fut> LoadData<R, (&Request,)> for F
where
    F: Fn(&Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<Vec<R>>> + Send + 'static,
{
    fn call(&self, request: &Request) -> BoxFuture<laravel::Result<Vec<R>>> {
        Box::pin(self(request))
    }
}

type Load<R> = Arc<dyn Fn(&Request) -> BoxFuture<laravel::Result<Vec<R>>> + Send + Sync>;
type Rule = Arc<dyn Fn(&Request) -> bool + Send + Sync>;
type RowKey<R> = Arc<dyn Fn(&R) -> String + Send + Sync>;

/// An in-memory table screen backed by any Rust struct or JSON value instead of a database model.
pub struct DataResource<R: Send + Sync + 'static> {
    name: &'static str,
    label: &'static str,
    icon: &'static str,
    group: &'static str,
    load: Load<R>,
    columns: Vec<Column<R>>,
    sortable_keys: Vec<&'static str>,
    searchable_keys: Vec<&'static str>,
    tabs: Vec<Tab<R>>,
    groups: Vec<GroupBy>,
    default_group: Option<(&'static str, &'static str)>,
    sort: &'static str,
    sizes: Vec<u64>,
    size: Option<u64>,
    table: Map<String, Value>,
    global: bool,
    exportable: bool,
    row_key: Option<RowKey<R>>,
    actions: Vec<Action<R>>,
    headers: Vec<Action<()>>,
    can_view: Rule,
    gate: OnceLock<Gate>,
}

impl<R: Send + Sync + 'static> DataResource<R> {
    /// Creates a custom non-model table screen with URL segment `name`, title `label`, and data
    /// loader `load` (`|| async { ... }` or `|req: &Request| async { ... }`).
    pub fn new<Args>(
        name: &'static str,
        label: &'static str,
        load: impl LoadData<R, Args>,
    ) -> Self {
        let load = Arc::new(load);
        Self {
            name,
            label,
            icon: "",
            group: "",
            load: Arc::new(move |req| load.call(req)),
            columns: Vec::new(),
            sortable_keys: Vec::new(),
            searchable_keys: Vec::new(),
            tabs: Vec::new(),
            groups: Vec::new(),
            default_group: None,
            sort: "",
            sizes: Vec::new(),
            size: None,
            table: Map::new(),
            global: false,
            exportable: false,
            row_key: None,
            actions: Vec::new(),
            headers: Vec::new(),
            can_view: Arc::new(|_| true),
            gate: OnceLock::new(),
        }
    }

    /// Sets the table columns.
    pub fn columns(mut self, columns: impl IntoIterator<Item = Column<R>>) -> Self {
        self.columns = columns.into_iter().collect();
        self
    }

    /// Marks the named columns as sortable in memory.
    pub fn sortable(mut self, keys: impl IntoIterator<Item = &'static str>) -> Self {
        self.sortable_keys = keys.into_iter().collect();
        self
    }

    /// Marks the named columns as searchable in memory.
    pub fn searchable(mut self, keys: impl IntoIterator<Item = &'static str>) -> Self {
        self.searchable_keys = keys.into_iter().collect();
        self
    }

    /// Sets preset tabs above the table.
    pub fn tabs(mut self, tabs: impl IntoIterator<Item = Tab<R>>) -> Self {
        self.tabs = tabs.into_iter().collect();
        self
    }

    /// Sets grouping options for the table.
    pub fn groups(mut self, groups: impl IntoIterator<Item = GroupBy>) -> Self {
        self.groups = groups.into_iter().collect();
        self
    }

    /// Sets the default active group and direction (`"asc"` or `"desc"`).
    pub fn default_group(mut self, key: &'static str, dir: &'static str) -> Self {
        self.default_group = Some((key, dir));
        self
    }

    /// Sets the default sort column, with `-` in front for descending.
    pub fn default_sort(mut self, key: &'static str) -> Self {
        self.sort = key;
        self
    }

    /// Sets selectable page sizes.
    pub fn per_page(mut self, sizes: impl IntoIterator<Item = u64>) -> Self {
        self.sizes = sizes.into_iter().collect();
        self
    }

    /// Sets the default page size.
    pub fn default_per_page(mut self, size: u64) -> Self {
        self.size = Some(size);
        self
    }

    /// Sets the screen's icon in the navigation menu.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = name;
        self
    }

    /// Groups the screen under `heading` in the navigation menu.
    pub fn group(mut self, heading: &'static str) -> Self {
        self.group = heading;
        self
    }

    /// A button on each row, as on a resource: `Action::new` or `Action::ask` on the row. It gets
    /// the row that load gives for the row's key. Its permission is `{screen}.action.{name}`.
    pub fn actions(mut self, actions: impl IntoIterator<Item = Action<R>>) -> Self {
        self.actions = actions.into_iter().collect();
        self
    }

    /// Buttons above the table, which act on no row: `Action::new` or `Action::ask` on `()`.
    /// Their permissions are `{screen}.action.{name}`, so the names must differ from the row
    /// actions' names.
    pub fn header_actions(mut self, actions: impl IntoIterator<Item = Action<()>>) -> Self {
        self.headers = actions.into_iter().collect();
        self
    }

    /// Shows the buttons of a row as icons only. A button without an icon keeps its text.
    pub fn icon_actions(mut self) -> Self {
        self.table.insert("iconActions".into(), true.into());
        self
    }

    /// Writes out the table's toolbar buttons, which are icons otherwise.
    pub fn text_buttons(mut self) -> Self {
        self.table.insert("textButtons".into(), true.into());
        self
    }

    /// Gives every second row a subtle background.
    pub fn striped(mut self) -> Self {
        self.table.insert("striped".into(), true.into());
        self
    }

    /// Refreshes the table periodically. Minimum interval is 1 second.
    pub fn poll(mut self, every: std::time::Duration) -> Self {
        self.table
            .insert("poll".into(), every.as_secs().max(1).into());
        self
    }

    /// Sets the empty state heading and description.
    pub fn empty(mut self, heading: &'static str, description: &'static str) -> Self {
        self.table.insert("empty".into(), heading.into());
        self.table
            .insert("emptyDescription".into(), description.into());
        self
    }

    /// Includes the table in the panel's global search.
    pub fn globally_searchable(mut self) -> Self {
        self.global = true;
        self
    }

    /// Enables streaming CSV export at `GET {prefix}/api/{name}/export`.
    pub fn exportable(mut self) -> Self {
        self.exportable = true;
        self
    }

    /// Sets how each row's unique string ID is extracted.
    pub fn row_key(mut self, read: impl Fn(&R) -> String + Send + Sync + 'static) -> Self {
        self.row_key = Some(Arc::new(read));
        self
    }

    /// Decides who may view the screen.
    pub fn allow_view(mut self, check: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Self {
        self.can_view = Arc::new(check);
        self
    }

    fn is_sortable(&self, c: &Column<R>) -> bool {
        c.data_sortable || self.sortable_keys.contains(&c.key)
    }

    fn is_searchable(&self, c: &Column<R>) -> bool {
        c.data_searchable || self.searchable_keys.contains(&c.key)
    }

    fn sizes(&self) -> Vec<u64> {
        if self.sizes.is_empty() {
            return vec![self.size.unwrap_or(PAGE_SIZE)];
        }
        self.sizes.clone()
    }

    fn size(&self) -> u64 {
        self.size.unwrap_or_else(|| self.sizes()[0])
    }

    fn allows(&self, request: &Request, permission: &str) -> bool {
        let name = format!("{}.{permission}", self.name);
        self.gate
            .get()
            .is_none_or(|gate| allows(gate, request, &name))
    }

    fn visible_to(&self, request: &Request) -> bool {
        self.allows(request, "view") && (self.can_view)(request)
    }

    fn seen(&self, request: &Request) -> laravel::Result<()> {
        match self.visible_to(request) {
            true => Ok(()),
            false => Err(laravel::abort(403)),
        }
    }

    /// The actions of a row that the visitor may run on it.
    fn can(&self, request: &Request, row: &R) -> Value {
        let names: Vec<&str> = self
            .actions
            .iter()
            .filter(|a| self.allows(request, &format!("action.{}", a.name)))
            .filter(|a| a.allowed(request, row))
            .map(|a| a.name)
            .collect();
        json!({ "update": false, "actions": names, "bulk": [] })
    }

    /// Runs the row action `action` on the row whose key is `id`.
    async fn act(
        &self,
        request: Request,
        id: &str,
        action: &str,
    ) -> laravel::Result<laravel::http::Response> {
        let Some(found) = self.actions.iter().find(|a| a.name == action) else {
            return Err(laravel::abort(404));
        };
        if !self.allows(&request, &format!("action.{action}")) {
            return Err(laravel::abort(403));
        }
        let rows = (self.load)(&request).await?;
        let at = rows.iter().enumerate().position(|(i, r)| {
            let shown = cells(&self.columns, r);
            self.row_id(r, &shown, i) == id
        });
        let Some(row) = at.and_then(|i| rows.into_iter().nth(i)) else {
            return Err(laravel::abort(404));
        };
        let words = crate::words::of(&request);
        run_action(found, request, row)
            .await
            .map(|answer| answer.or_said(|message| json!({ "message": words.word(&message) })))
    }

    /// Runs the header action `action`.
    async fn head(
        &self,
        request: Request,
        action: &str,
    ) -> laravel::Result<laravel::http::Response> {
        let exists = self.headers.iter().any(|a| a.name == action);
        if exists && !self.allows(&request, &format!("action.{action}")) {
            return Err(laravel::abort(403));
        }
        let words = crate::words::of(&request);
        crate::action::answer(&self.headers, action, request, ())
            .await
            .map(|answer| answer.or_said(|message| json!({ "message": words.word(&message) })))
    }

    fn row_id(&self, row: &R, row_cells: &Map<String, Value>, fallback_index: usize) -> String {
        if let Some(read) = &self.row_key {
            return read(row);
        }
        if let Some(v) = row_cells.get("id").filter(|v| !v.is_null()) {
            let s = csv_value(v);
            if !s.is_empty() {
                return s;
            }
        }
        (fallback_index + 1).to_string()
    }

    fn resolve_tab(&self, request: &Request) -> laravel::Result<Option<&Tab<R>>> {
        let asked = all(request, "tab")
            .into_iter()
            .next()
            .filter(|t| !t.is_empty());
        if let Some(name) = asked {
            let tab = self
                .tabs
                .iter()
                .find(|t| t.name == name)
                .ok_or_else(|| InvalidInput::new().with("tab", "There is no such tab."))?;
            return Ok(Some(tab));
        }
        Ok(self.tabs.iter().find(|t| t.default))
    }

    fn resolve_group(
        &self,
        request: &Request,
    ) -> laravel::Result<Option<(&'static str, &'static str)>> {
        let asked_group = all(request, "group")
            .into_iter()
            .next()
            .filter(|g| !g.is_empty());
        let asked_dir = all(request, "groupDir")
            .into_iter()
            .next()
            .filter(|d| !d.is_empty());
        if let Some(dir) = asked_dir.as_deref()
            && !["asc", "desc"].contains(&dir)
        {
            return Err(InvalidInput::new()
                .with("groupDir", "This must be asc or desc.")
                .into());
        }
        if let Some(raw) = asked_group {
            let (key, neg) = raw
                .strip_prefix('-')
                .map_or((raw.as_str(), false), |k| (k, true));
            let Some(group) = self.groups.iter().find(|g| g.key == key) else {
                return Err(InvalidInput::new()
                    .with("group", "There is no such group.")
                    .into());
            };
            let dir = match asked_dir.as_deref() {
                Some("desc") => "desc",
                Some("asc") => "asc",
                _ if neg => "desc",
                _ => "asc",
            };
            return Ok(Some((group.key, dir)));
        }
        Ok(self.default_group)
    }

    fn resolve_sort(&self, request: &Request) -> laravel::Result<Option<(&Column<R>, bool)>> {
        let asked = all(request, "sort")
            .into_iter()
            .next()
            .filter(|s| !s.is_empty());
        let sort = asked
            .as_deref()
            .or(Some(self.sort).filter(|s| !s.is_empty()));
        let Some(sort) = sort else {
            return Ok(None);
        };
        let (key, desc) = sort.strip_prefix('-').map_or((sort, false), |k| (k, true));
        let col = self
            .columns
            .iter()
            .find(|c| c.key == key && self.is_sortable(c))
            .ok_or_else(|| InvalidInput::new().with("sort", "This column can't be sorted."))?;
        Ok(Some((col, desc)))
    }

    fn search_matches(&self, row: &R, needle: &str) -> bool {
        let row_cells = cells(&self.columns, row);
        self.columns
            .iter()
            .filter(|c| self.is_searchable(c))
            .any(|c| {
                row_cells
                    .get(c.key)
                    .map(csv_value)
                    .is_some_and(|s| fold_lower(&s).contains(needle))
            })
    }

    fn sort_rows(
        &self,
        rows: &mut [(&R, String, Map<String, Value>)],
        group: Option<(&'static str, &'static str)>,
        sort: Option<(&Column<R>, bool)>,
    ) {
        if group.is_none() && sort.is_none() {
            return;
        }
        rows.sort_by(|a, b| {
            if let Some((g_key, g_dir)) = group {
                let va = a.2.get(g_key).unwrap_or(&Value::Null);
                let vb = b.2.get(g_key).unwrap_or(&Value::Null);
                let ord = compare_cell_values(va, vb);
                let ord = if g_dir == "desc" { ord.reverse() } else { ord };
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            if let Some((col, desc)) = sort {
                let va = a.2.get(col.key).unwrap_or(&Value::Null);
                let vb = b.2.get(col.key).unwrap_or(&Value::Null);
                let ord = compare_cell_values(va, vb);
                let ord = if desc { ord.reverse() } else { ord };
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            std::cmp::Ordering::Equal
        });
    }

    async fn index(&self, request: &Request) -> laravel::Result<Value> {
        let size = match all(request, "perPage").into_iter().next() {
            Some(text) if !text.is_empty() => self
                .sizes()
                .into_iter()
                .find(|n| n.to_string() == text)
                .ok_or_else(|| {
                    InvalidInput::new().with("perPage", "This is not one of the sizes.")
                })?,
            _ => self.size(),
        };
        let page_num = match all(request, "page").into_iter().next() {
            Some(text) if !text.is_empty() => text
                .parse::<u64>()
                .ok()
                .filter(|&n| n >= 1)
                .ok_or_else(|| InvalidInput::new().with("page", "The page must be at least 1."))?,
            _ => 1,
        };
        let active_tab = self.resolve_tab(request)?;
        let active_group = self.resolve_group(request)?;
        let active_sort = self.resolve_sort(request)?;

        let all_rows = (self.load)(request).await?;
        let needle = all(request, "search")
            .into_iter()
            .find(|t| !t.is_empty())
            .map(|t| fold_lower(&t));

        // Each row keeps its place in what load gave, which is its key when it has none.
        let searched: Vec<(usize, &R)> = all_rows
            .iter()
            .enumerate()
            .filter(|(_, r)| needle.as_ref().is_none_or(|n| self.search_matches(r, n)))
            .collect();

        let mut tab_counts = Map::new();
        if !self.tabs.is_empty() {
            for tab in &self.tabs {
                let count = match &tab.row_filter {
                    Some(f) => searched.iter().filter(|(_, r)| f(r)).count(),
                    None => searched.len(),
                };
                tab_counts.insert(tab.name.into(), json!(count));
            }
        }

        let filtered: Vec<(usize, &R)> = match active_tab.and_then(|t| t.row_filter.as_ref()) {
            Some(f) => searched.into_iter().filter(|(_, r)| f(r)).collect(),
            None => searched,
        };

        let summaries = if self.columns.iter().any(|c| !c.summaries.is_empty()) {
            let rows: Vec<&R> = filtered.iter().map(|(_, r)| *r).collect();
            compute_summaries_from_refs(&self.columns, &rows)
        } else {
            Map::new()
        };

        let mut rendered: Vec<(&R, String, Map<String, Value>)> = filtered
            .into_iter()
            .map(|(i, r)| {
                let row_cells = cells(&self.columns, r);
                let id = self.row_id(r, &row_cells, i);
                (r, id, row_cells)
            })
            .collect();

        self.sort_rows(&mut rendered, active_group, active_sort);

        let total = rendered.len() as u64;
        let last_page = total.div_ceil(size).max(1);
        let start = ((page_num - 1).saturating_mul(size)) as usize;
        let page_rows: Vec<Value> = rendered
            .into_iter()
            .skip(start)
            .take(size as usize)
            .map(|(row, id, row_cells)| {
                json!({
                    "id": id,
                    "cells": row_cells,
                    "can": self.can(request, row),
                })
            })
            .collect();

        let mut out = json!({
            "data": page_rows,
            "total": total,
            "page": page_num,
            "lastPage": last_page,
        });
        if !tab_counts.is_empty() {
            out["tabCounts"] = Value::Object(tab_counts);
        }
        if !summaries.is_empty() {
            out["summaries"] = Value::Object(summaries);
        }
        if let Some((g_key, g_dir)) = active_group {
            out["group"] = json!({ "key": g_key, "dir": g_dir });
        }
        Ok(out)
    }

    async fn export(self: Arc<Self>, request: Request) -> laravel::Result<Response> {
        if !self.exportable {
            return Err(laravel::abort(404));
        }
        let active_tab = self.resolve_tab(&request)?;
        let active_group = self.resolve_group(&request)?;
        let active_sort = self.resolve_sort(&request)?;

        let raw_ids: Vec<String> = all(&request, "ids")
            .into_iter()
            .flat_map(|s| {
                s.split(',')
                    .map(|part| part.trim().to_owned())
                    .collect::<Vec<_>>()
            })
            .filter(|s| !s.is_empty())
            .collect();
        if raw_ids.len() > BULK_NAMED {
            return Err(InvalidInput::new()
                .with("ids", "Choose at most 500 records.")
                .into());
        }

        let all_rows = (self.load)(&request).await?;
        let needle = all(&request, "search")
            .into_iter()
            .find(|t| !t.is_empty())
            .map(|t| fold_lower(&t));
        let tab_filter = active_tab.and_then(|t| t.row_filter.as_ref());

        let mut rendered: Vec<(&R, String, Map<String, Value>)> = all_rows
            .iter()
            .enumerate()
            .filter(|(_, r)| match &needle {
                Some(needle) => self.search_matches(r, needle),
                None => true,
            })
            .filter(|(_, r)| match tab_filter {
                Some(f) => f(r),
                None => true,
            })
            .map(|(i, r)| {
                let row_cells = cells(&self.columns, r);
                let id = self.row_id(r, &row_cells, i);
                (r, id, row_cells)
            })
            .filter(|(_, id, _)| raw_ids.is_empty() || raw_ids.iter().any(|wanted| wanted == id))
            .collect();

        self.sort_rows(&mut rendered, active_group, active_sort);

        let selected = export_columns(&self.columns, &request);
        let lines: Vec<String> = rendered
            .into_iter()
            .map(|(_, _, row_cells)| {
                let values: Vec<String> = selected
                    .iter()
                    .map(|c| format_export_cell(c, row_cells.get(c.key)))
                    .collect();
                csv_line(values.iter().map(String::as_str))
            })
            .collect();

        let header = {
            let mut h = String::from("\u{FEFF}");
            let words = crate::words::of(&request);
            let heads: Vec<String> = selected.iter().map(|c| c.label_in(&words)).collect();
            h.push_str(&csv_line(heads.iter().map(String::as_str)));
            h
        };

        let _ = twice(request);
        let stream = stream! {
            yield header;
            for line in lines {
                yield line;
            }
        };

        Ok(Download::stream(format!("{}.csv", self.name), stream)
            .content_type("text/csv; charset=utf-8")
            .into_response())
    }
}

impl<R: Serialize + Send + Sync + 'static> DataResource<R> {
    /// Defines columns by reading keys via `serde::Serialize`.
    pub fn json_columns(
        mut self,
        cols: impl IntoIterator<Item = (&'static str, &'static str)>,
    ) -> Self {
        self.columns = cols
            .into_iter()
            .map(|(key, label)| json_column(key, label))
            .collect();
        self
    }
}

fn compare_cell_values(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        _ => csv_value(a).cmp(&csv_value(b)),
    }
}

fn compute_summaries_from_refs<R: 'static>(
    columns: &[Column<R>],
    rows: &[&R],
) -> Map<String, Value> {
    // Reuse the shared memory summary logic via a lightweight adapter.
    let adapted: Vec<Column<&R>> = columns
        .iter()
        .filter(|c| !c.summaries.is_empty())
        .map(|c| {
            let read = c.read.clone();
            let mut col = text(c.key, c.label, move |r: &&R| read(*r));
            col.summaries = c.summaries.clone();
            col
        })
        .collect();
    compute_memory_summaries(&adapted, rows)
}

impl<R: Send + Sync + 'static> Screen for DataResource<R> {
    fn name(&self) -> &'static str {
        self.name
    }

    fn menu_group(&self) -> &'static str {
        self.group
    }

    fn check(&self) -> Result<(), String> {
        for c in &self.columns {
            c.check()?;
        }
        for (i, a) in self.actions.iter().enumerate() {
            if a.name.is_empty() || self.actions[..i].iter().any(|b| b.name == a.name) {
                return Err(format!(
                    "larakit: action {:?} of {} needs a unique name",
                    a.name, self.name
                ));
            }
            a.meta.check("action")?;
            if let Some(form) = &a.form {
                (form.check)()?;
            }
        }
        for (i, a) in self.headers.iter().enumerate() {
            let taken = self.headers[..i]
                .iter()
                .map(|b| b.name)
                .chain(self.actions.iter().map(|b| b.name));
            if a.name.is_empty() || taken.into_iter().any(|b| b == a.name) {
                return Err(format!(
                    "larakit: header action {:?} of {} needs a name that no other action has",
                    a.name, self.name
                ));
            }
            a.meta.check("header action")?;
            if let Some(form) = &a.form {
                (form.check)()?;
            }
        }
        if self.global && !self.columns.iter().any(|c| self.is_searchable(c)) {
            return Err(format!(
                "larakit: {} is globally searchable, so it needs a searchable column",
                self.name
            ));
        }
        let mut default_tabs = 0;
        for (i, t) in self.tabs.iter().enumerate() {
            t.check(self.name)?;
            if self.tabs[..i].iter().any(|b| b.name == t.name) {
                return Err(format!(
                    "larakit: {} has two tabs named {:?}",
                    self.name, t.name
                ));
            }
            if t.default {
                default_tabs += 1;
            }
        }
        if default_tabs > 1 {
            return Err(format!(
                "larakit: {}: only one tab can be the default",
                self.name
            ));
        }
        for (i, g) in self.groups.iter().enumerate() {
            g.check(self.name)?;
            if self.groups[..i].iter().any(|b| b.key == g.key) {
                return Err(format!(
                    "larakit: {} has two groups named {:?}",
                    self.name, g.key
                ));
            }
        }
        if let Some((key, dir)) = self.default_group {
            if !self.groups.iter().any(|g| g.key == key) {
                return Err(format!(
                    "larakit: {}: the default group {key:?} is not in groups",
                    self.name
                ));
            }
            if !["asc", "desc"].contains(&dir) {
                return Err(format!(
                    "larakit: {}: the default group direction must be asc or desc, not {dir:?}",
                    self.name
                ));
            }
        }
        let sort = self.sort.trim_start_matches('-');
        if !sort.is_empty()
            && !self
                .columns
                .iter()
                .any(|c| c.key == sort && self.is_sortable(c))
        {
            return Err(format!(
                "larakit: {}: the default sort {sort:?} is not a sortable column",
                self.name
            ));
        }
        let sizes = self.sizes();
        if !sizes.iter().all(|n| (1..=MAX_PAGE_SIZE).contains(n)) {
            return Err(format!(
                "larakit: {}: a page has from 1 to {MAX_PAGE_SIZE} records",
                self.name
            ));
        }
        if !sizes.contains(&self.size()) {
            return Err(format!(
                "larakit: {}: per_page does not have {}",
                self.name,
                self.size()
            ));
        }
        Ok(())
    }

    fn types(&self) -> Vec<(&'static str, &'static str)> {
        let forms = self
            .actions
            .iter()
            .filter_map(|a| a.form.as_ref().map(|f| &f.kinds))
            .chain(
                self.headers
                    .iter()
                    .filter_map(|a| a.form.as_ref().map(|f| &f.kinds)),
            )
            .flat_map(|kinds| kinds.iter().map(|k| ("field", *k)));
        self.columns
            .iter()
            .map(|c| ("column", c.kind))
            .chain(forms)
            .collect()
    }

    fn icons(&self) -> Vec<&'static str> {
        let forms = self
            .actions
            .iter()
            .filter_map(|a| a.form.as_ref().map(|f| &f.icons))
            .chain(
                self.headers
                    .iter()
                    .filter_map(|a| a.form.as_ref().map(|f| &f.icons)),
            )
            .flat_map(|icons| icons.iter().copied());
        self.columns
            .iter()
            .map(|c| c.look.icon)
            .chain(self.tabs.iter().map(|t| t.icon))
            .chain(self.actions.iter().map(|a| a.icon))
            .chain(self.headers.iter().map(|a| a.icon))
            .chain(forms)
            .chain([self.icon])
            .collect()
    }

    fn components(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .columns
            .iter()
            .map(|c| c.custom.component)
            .chain(self.actions.iter().map(|a| a.custom.component))
            .chain(self.headers.iter().map(|a| a.custom.component))
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn define(&self, request: &Request) -> Value {
        let words = crate::words::of(request);
        let mut table = self.table.clone();
        if self.exportable {
            table.insert("exportable".into(), true.into());
        }
        if let Some((key, dir)) = self.default_group {
            table.insert("defaultGroup".into(), json!(key));
            table.insert("defaultGroupDir".into(), json!(dir));
        }
        let mut v = json!({
            "name": self.name,
            "label": self.label,
            "icon": self.icon,
            "group": self.group,
            "canCreate": false,
            "view": false,
            "columns": self.columns.iter().map(|c| {
                let mut v = c.define(&words);
                v["sortable"] = self.is_sortable(c).into();
                v["searchable"] = self.is_searchable(c).into();
                v
            }).collect::<Vec<_>>(),
            "fields": [],
            "form": { "items": [] },
            "actions": self.actions.iter().map(|a| a.define(request)).collect::<Vec<_>>(),
            "headerActions": self.headers.iter()
                .filter(|a| self.allows(request, &format!("action.{}", a.name)) && a.allowed(request, &()))
                .map(|a| a.define(request)).collect::<Vec<_>>(),
            "bulk": [],
            "filters": [],
            "sort": self.sort,
            "perPage": self.size(),
            "perPages": self.sizes(),
            "table": table,
        });
        if self.global {
            v["globalSearch"] = true.into();
        }
        if !self.tabs.is_empty() {
            v["tabs"] = self.tabs.iter().map(Tab::define).collect();
        }
        if !self.groups.is_empty() {
            v["groups"] = self.groups.iter().map(GroupBy::define).collect();
        }
        if let Some((key, dir)) = self.default_group {
            v["defaultGroup"] = json!(key);
            v["defaultGroupDir"] = json!(dir);
        }
        v
    }

    fn visible(&self, request: &Request) -> bool {
        self.visible_to(request)
    }

    fn bind(&self, gate: Gate) {
        let _ = self.gate.set(gate);
    }

    fn permissions(&self) -> Vec<Permission> {
        let mut list = vec![Permission::new(
            format!("{}.view", self.name),
            "View",
            self.label,
        )];
        let headers = self.headers.iter().map(|a| (a.name, a.label));
        for (name, label) in self
            .actions
            .iter()
            .map(|a| (a.name, a.label))
            .chain(headers)
        {
            list.push(Permission::new(
                format!("{}.action.{}", self.name, name),
                label,
                self.label,
            ));
        }
        list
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
        let list = self.clone();
        route.get(&base, move |req: Request| {
            let s = list.clone();
            Box::pin(async move {
                s.seen(&req)?;
                s.index(&req).await.map(Json)
            }) as BoxFuture<laravel::Result<Json<Value>>>
        });
        let exp = self.clone();
        route.get(&format!("{base}/export"), move |req: Request| {
            let s = exp.clone();
            Box::pin(async move {
                s.seen(&req)?;
                s.export(req).await
            }) as BoxFuture<laravel::Result<Response>>
        });
        let head = self.clone();
        crate::action::action_routes(
            route,
            &format!("{base}/actions/{{action}}"),
            move |Params((action, _)): Params<(String, Option<String>)>, req: Request| {
                let s = head.clone();
                Box::pin(async move {
                    s.seen(&req)?;
                    s.head(req, &action).await
                }) as BoxFuture<laravel::Result<Response>>
            },
        );
        let row = self;
        crate::action::action_routes(
            route,
            &format!("{base}/{{id}}/actions/{{action}}"),
            move |Params((id, action, _)): Params<(String, String, Option<String>)>,
                  req: Request| {
                let s = row.clone();
                Box::pin(async move {
                    s.seen(&req)?;
                    s.act(req, &id, &action).await
                }) as BoxFuture<laravel::Result<Response>>
            },
        );
    }

    fn lookup<'a>(
        &'a self,
        request: &'a Request,
        text: &'a str,
    ) -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<Option<Value>>> + Send + 'a>> {
        Box::pin(async move {
            if !self.global || !self.visible_to(request) {
                return Ok(None);
            }
            let needle = fold_lower(text);
            let rows = (self.load)(request).await?;
            let searched: Vec<&Column<R>> = self
                .columns
                .iter()
                .filter(|c| self.is_searchable(c))
                .collect();
            let results: Vec<Value> = rows
                .iter()
                .enumerate()
                .filter(|(_, r)| self.search_matches(r, &needle))
                .take(FOUND)
                .map(|(i, r)| {
                    let shown = cells(&self.columns, r);
                    let id = self.row_id(r, &shown, i);
                    let mut said: Vec<String> = searched
                        .iter()
                        .filter_map(|c| match shown.get(c.key) {
                            None | Some(Value::Null) => None,
                            Some(Value::String(s)) if s.is_empty() => None,
                            Some(Value::String(s)) => Some(s.clone()),
                            Some(other) => Some(other.to_string()),
                        })
                        .collect();
                    if said.is_empty() {
                        said.push(format!("#{id}"));
                    }
                    let title = said.remove(0);
                    json!({ "id": id, "title": title, "details": said })
                })
                .collect();
            Ok(Some(json!({
                "screen": self.name,
                "label": self.label,
                "results": results,
            })))
        })
    }

    fn badge<'a>(
        &'a self,
        _request: &'a Request,
    ) -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<u64>> + Send + 'a>> {
        Box::pin(async { Ok(0) })
    }
}

impl<R: Send + Sync + 'static> crate::inertia_pages::ListScreen for DataResource<R> {
    fn key(&self) -> &'static str {
        self.name
    }
    fn seen(&self, request: &Request) -> laravel::Result<()> {
        DataResource::seen(self, request)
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
}
