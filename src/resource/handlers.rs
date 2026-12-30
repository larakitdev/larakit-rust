use laravel::db::{self, Builder, Driver};
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::model::Model;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use super::tabs::Tab;
use super::{Resource, compute_summaries, upload};
use crate::choice::{ASKED, Choice, Remote, SHOWN};
use crate::column::cells;
use crate::filter::Filter;
use crate::form::{CREATE, EDIT, guard};
use crate::hash::sha256_hex;
use crate::permission::twice;

#[laravel::query]
struct List {
    sort: Option<String>,
}

fn pairs(request: &Request) -> impl Iterator<Item = (String, String)> {
    let query = request.uri().query().unwrap_or("").to_owned();
    // A search or a filter with a NUL finds nothing, and PostgreSQL refuses it.
    let pairs: Vec<_> = form_urlencoded::parse(query.replace("%00", "").as_bytes())
        .into_owned()
        .collect();
    pairs.into_iter()
}

/// Every value of a name. It may come many times, which a query struct can't say.
pub(crate) fn all(request: &Request, name: &str) -> Vec<String> {
    pairs(request)
        .filter(|(key, _)| key == name)
        .map(|(_, value)| value)
        .collect()
}

/// Gives the choices that a select asks for.
async fn answer(remote: &Remote, request: &Request) -> laravel::Result<Value> {
    let values = all(request, "value");
    if values.len() > ASKED {
        return Err(InvalidInput::new()
            .with("value", crate::words::say(request, "server.tooManyValues"))
            .into());
    }
    let asked = !values.is_empty();
    let mut list = if asked {
        (remote.find)(values).await?
    } else {
        let text = all(request, "search")
            .into_iter()
            .next()
            .unwrap_or_default();
        (remote.search)(text.trim().to_owned()).await?
    };
    let more = !asked && list.len() > SHOWN;
    if more {
        list.truncate(SHOWN);
    }
    let options: Vec<Value> = list.iter().map(Choice::define).collect();
    Ok(json!({ "options": options, "more": more }))
}

/// SQLite has no row locks. A write that changes nothing takes its only lock now.
pub(crate) async fn lock_sqlite<M: Model>(tx: &mut db::Transaction<'_>) -> laravel::Result<()> {
    if tx.driver() == Driver::Sqlite {
        let key = M::META.key.name();
        let sql = format!(
            "update \"{}\" set \"{key}\" = \"{key}\" where 1 = 0",
            M::META.table
        );
        tx.query(db::AssertSqlSafe(sql)).statement().await?;
    }
    Ok(())
}

pub(crate) fn connection<M: Model>() -> laravel::Result<db::Connection> {
    Ok(match M::META.connection {
        Some(name) => db::connection(name)?,
        None => db::default_connection()?,
    })
}

impl<M: Model> Resource<M> {
    /// Refuses a visitor who may not see the screen.
    pub(crate) fn seen(&self, request: &Request) -> laravel::Result<()> {
        match self.visible_to(request) {
            true => Ok(()),
            false => Err(laravel::abort(403)),
        }
    }

    /// Reads the record of the address, as long as the visitor may see it.
    pub(crate) async fn found(&self, request: &Request, key: &str) -> laravel::Result<M> {
        let m = self.find(request, key, false).await?;
        if !(self.can_view_record)(request, &m) {
            return Err(laravel::abort(404));
        }
        Ok(m)
    }

    fn can(&self, request: &Request, m: &M) -> Value {
        let names: Vec<_> = self
            .all_actions()
            .filter(|a| self.allows(request, &format!("action.{}", a.name)))
            .filter(|a| a.allowed(request, m))
            .map(|a| a.name)
            .collect();
        let bulk: Vec<_> = self
            .all_bulk()
            .filter(|a| self.allows(request, &self.bulk_permission(a.name)))
            .filter(|a| a.allowed(request, m))
            .map(|a| a.name)
            .collect();
        let mut out =
            json!({ "update": self.may_update(request, m), "actions": names, "bulk": bulk });
        if self
            .columns
            .iter()
            .any(|c| c.editable.as_ref().is_some_and(|e| e.has_custom_allow))
        {
            let can_write = self.allows(request, "update") && (self.can_update)(request, m);
            let edit_cols: Map<String, Value> = self
                .columns
                .iter()
                .filter_map(|c| {
                    let e = c.editable.as_ref()?;
                    Some((c.key.into(), json!(can_write && (e.allow)(request, m))))
                })
                .collect();
            out["editColumns"] = Value::Object(edit_cols);
        }
        out
    }

    /// Reads the form values that this visitor sees, and a deterministic SHA-256 version.
    fn state(&self, request: &Request, m: &M, roles: &Value) -> (String, Value) {
        let values: Map<String, Value> = self
            .fields
            .iter()
            .filter(|f| f.form.seen(EDIT, request) && !f.form.secret())
            .map(|f| {
                (
                    f.key.into(),
                    if f.roles { roles.clone() } else { f.value(m) },
                )
            })
            .collect();
        let values = Value::Object(values);
        let raw = serde_json::to_vec(&values).unwrap_or_default();
        (sha256_hex(&raw), values)
    }

    /// The roles of a record, for a roles field. Without one, nothing is read.
    async fn roles_of(&self, m: &M) -> laravel::Result<Value> {
        if !self.fields.iter().any(|f| f.roles) {
            return Ok(Value::Null);
        }
        crate::rolesfield::value(&M::META.key.get(m).to_string()).await
    }

    /// What the form sent for a roles field, if it has one and sent it.
    fn sent_roles(
        &self,
        request: &Request,
    ) -> laravel::Result<Option<(&'static str, Vec<String>)>> {
        let Some(field) = self.fields.iter().find(|f| f.roles) else {
            return Ok(None);
        };
        let body = request.json::<Value>().unwrap_or(Value::Null);
        Ok(crate::rolesfield::sent(request, &body, field.key)?.map(|sent| (field.key, sent)))
    }

    pub(crate) async fn find(
        &self,
        request: &Request,
        key: &str,
        lock: bool,
    ) -> laravel::Result<M> {
        // A key that can't be read as the model's key type matches no record.
        let key = crate::parse_key::<M::Key>(key).ok_or_else(|| laravel::abort(404))?;
        let query = (self.query)(request);
        let query = if lock { query.lock_for_update() } else { query };
        query.find_or_fail(key).await
    }

    fn resolve_tab(&self, request: &Request) -> laravel::Result<Option<&Tab<M>>> {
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

    /// Limits `q` to what the request's search, filters, and active tab ask for.
    pub(crate) fn filtered_query(&self, request: &Request) -> laravel::Result<Builder<M>> {
        let base = self.narrow(request, (self.query)(request))?;
        let Some(tab) = self.resolve_tab(request)? else {
            return Ok(base);
        };
        Ok(match &tab.query {
            Some(f) => f(base),
            None => base,
        })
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

    pub(crate) fn apply_ordering(
        &self,
        request: &Request,
        mut q: Builder<M>,
        sort: Option<&str>,
    ) -> laravel::Result<(Builder<M>, bool)> {
        if let Some((group_key, group_dir)) = self.resolve_group(request)? {
            let desc = group_dir == "desc";
            if let Some(order) = self
                .columns
                .iter()
                .find(|c| c.key == group_key)
                .and_then(|c| c.sort.as_ref())
            {
                q = q.order_by(order(desc));
            } else {
                let col = if group_key.contains('.') {
                    db::col(group_key)
                } else {
                    db::col(format!("{}.{}", M::META.table, group_key))
                };
                q = q.order_by(if desc { col.desc() } else { col.asc() });
            }
        }
        let mut backwards = false;
        if let Some(sort) = sort.or(Some(self.sort).filter(|s| !s.is_empty())) {
            let (key, desc) = sort.strip_prefix('-').map_or((sort, false), |k| (k, true));
            backwards = desc;
            match self
                .columns
                .iter()
                .find(|c| c.key == key)
                .and_then(|c| c.sort.as_ref())
            {
                Some(order) => q = q.order_by(order(desc)),
                None => {
                    return Err(InvalidInput::new()
                        .with("sort", crate::words::say(request, "server.notSortable"))
                        .into());
                }
            }
        }
        Ok((q, backwards))
    }

    /// Limits `q` to what the request's search and filters ask for.
    pub(crate) fn narrow(
        &self,
        request: &Request,
        mut q: Builder<M>,
    ) -> laravel::Result<Builder<M>> {
        let mut names: Vec<String> = pairs(request).map(|(key, _)| key).collect();
        names.sort();
        names.dedup();
        for key in names {
            let Some(name) = key.strip_prefix("filter.") else {
                continue;
            };
            let Some(filter) = self.filters.iter().find(|f| f.field.key == name) else {
                return Err(InvalidInput::new()
                    .with(key, crate::words::say(request, "server.noFilter"))
                    .into());
            };
            if let Some(condition) = filter.read(request, all(request, &key))? {
                q = q.filter(condition);
            }
        }
        let Some(text) = all(request, "search").into_iter().find(|t| !t.is_empty()) else {
            return Ok(q);
        };
        if text.chars().count() > 100 {
            return Err(InvalidInput::new()
                .with("search", crate::words::say(request, "server.searchTooLong"))
                .into());
        }
        let found = self.columns.iter().filter_map(|c| c.search.as_ref());
        Ok(q.filter(db::any(found.map(|s| s(&text)))))
    }

    /// The choices of a filter that asks the server.
    pub(crate) async fn filter_choices(
        &self,
        name: &str,
        request: &Request,
    ) -> laravel::Result<Value> {
        let filter = self.filters.iter().find(|f| f.field.key == name);
        match filter.and_then(Filter::remote) {
            Some(remote) => answer(remote, request).await,
            None => Err(laravel::abort(404)),
        }
    }

    pub(crate) async fn index(&self, request: &Request) -> laravel::Result<Value> {
        let list: List = request.query().await?;
        let size = match all(request, "perPage").into_iter().next() {
            Some(text) if !text.is_empty() => self
                .sizes()
                .into_iter()
                .find(|n| n.to_string() == text)
                .ok_or_else(|| {
                    InvalidInput::new()
                        .with("perPage", crate::words::say(request, "server.notSize"))
                })?,
            _ => self.size(),
        };
        let base = self.narrow(request, (self.query)(request))?;
        let active_tab = self.resolve_tab(request)?;
        let q = match active_tab.and_then(|t| t.query.as_ref()) {
            Some(f) => f(base.clone()),
            None => base.clone(),
        };
        let mut tab_counts = Map::new();
        if !self.tabs.is_empty() {
            for tab in &self.tabs {
                let tq = match &tab.query {
                    Some(f) => f(base.clone()),
                    None => base.clone(),
                };
                tab_counts.insert(tab.name.into(), json!(tq.count().await?));
            }
        }
        let summaries = compute_summaries(&self.columns, &q).await?;
        let active_group = self.resolve_group(request)?;
        let sort = list.sort.as_deref().filter(|s| !s.is_empty());
        let (q, backwards) = self.apply_ordering(request, q, sort)?;
        // The key makes the order, and so the pages, stable. It goes the same way, so one index
        // serves both.
        let key = match backwards {
            true => M::META.key.desc(),
            false => M::META.key.asc(),
        };
        let page = q.order_by(key).paginate(size).await?;
        let rows: Vec<Value> = page
            .items()
            .iter()
            .filter(|m| (self.can_view_record)(request, m))
            .map(|m| {
                let cells = cells(&self.columns, m);
                json!({ "id": M::META.key.get(m).to_string(), "cells": cells, "can": self.can(request, m) })
            })
            .collect();
        let mut out = json!({
            "data": rows,
            "total": page.total(),
            "page": page.current_page(),
            "lastPage": page.last_page(),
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

    pub(crate) async fn show(&self, request: &Request, key: &str) -> laravel::Result<Value> {
        let m = self.found(request, key).await?;
        self.shown(request, &m).await
    }

    /// A record as its form and view show it.
    pub(crate) async fn shown(&self, request: &Request, m: &M) -> laravel::Result<Value> {
        let roles = self.roles_of(m).await?;
        let (version, values) = self.state(request, m, &roles);
        // The cells show it as the table does, such as on a view page.
        let cells = cells(&self.columns, m);
        let mut out = json!({
            "id": M::META.key.get(m).to_string(),
            "version": version,
            "values": values,
            "cells": cells,
            "can": self.can(request, m),
        });
        if !self.infolist_entries.is_empty() {
            let infolist: Map<String, Value> = self
                .infolist_entries
                .iter()
                .filter(|e| e.seen(request))
                .map(|e| (e.key.into(), e.value(m)))
                .collect();
            out["infolist"] = Value::Object(infolist);
        }
        Ok(out)
    }

    /// The select that a request names: a field of the form, or with a repeater named, a field of
    /// that repeater's rows. The second is the field whose permissions decide, which is the
    /// repeater for a row's select.
    fn pick(
        &self,
        repeater: Option<&str>,
        name: &str,
    ) -> Option<(Select<'_, M>, &crate::resource::Field<M>)> {
        let Some(repeater) = repeater else {
            let field = self.fields.iter().find(|f| f.key == name)?;
            return Some((Select::Own(field), field));
        };
        let gate = self
            .fields
            .iter()
            .find(|f| f.key == repeater && f.kind == "repeater")?;
        let row = gate.repeater.as_ref()?.iter().find(|f| f.key == name)?;
        Some((Select::Row(row), gate))
    }

    /// The choices of a select that asks the server.
    pub(crate) async fn choose(
        &self,
        repeater: Option<&str>,
        name: &str,
        request: &Request,
    ) -> laravel::Result<Value> {
        let Some((sel, gate)) = self.pick(repeater, name) else {
            return Err(laravel::abort(404));
        };
        let Some(remote) = sel.choosing().remote.as_ref() else {
            return Err(laravel::abort(404));
        };
        // The options are for those who fill in the form. Someone who only looks gets the labels
        // of what a record they may see already has, and nothing else.
        let fills = self.may_create(request) && gate.form.open(CREATE, request)
            || self.update.is_some()
                && self.allows(request, "update")
                && gate.form.open(EDIT, request);
        if !fills && !self.holds(&sel, gate, request).await {
            return Err(laravel::abort(403));
        }
        answer(remote, request).await
    }

    /// Whether every value asked for is one that the record of `record` has in this field, and
    /// the visitor may see that record and the field.
    async fn holds(
        &self,
        sel: &Select<'_, M>,
        gate: &crate::resource::Field<M>,
        request: &Request,
    ) -> bool {
        let asked = all(request, "value");
        let Some(record) = all(request, "record").into_iter().next() else {
            return false;
        };
        if asked.is_empty() || !gate.form.seen(EDIT, request) {
            return false;
        }
        let Ok(m) = self.found(request, &record).await else {
            return false;
        };
        let has: Vec<String> = match sel {
            Select::Row(row) => row_values(&gate.value(&m), row.key),
            Select::Own(field) => match field.value(&m) {
                Value::Array(list) => list.iter().map(text).collect(),
                Value::Null => Vec::new(),
                v => vec![text(&v)],
            },
        };
        asked.iter().all(|v| has.contains(v))
    }

    /// Adds an option to a select.
    pub(crate) async fn add_choice(
        &self,
        repeater: Option<&str>,
        name: &str,
        request: Request,
    ) -> laravel::Result<Response> {
        let Some((sel, gate)) = self.pick(repeater, name) else {
            return Err(laravel::abort(404));
        };
        let Some(new) = sel.choosing().creating.as_ref() else {
            return Err(laravel::abort(404));
        };
        let open = gate.form.open(CREATE, &request) || gate.form.open(EDIT, &request);
        // Adding an option writes a record, so it needs a form that this visitor may send.
        let writes =
            self.may_create(&request) || self.update.is_some() && self.allows(&request, "update");
        let allowed = writes && open && new.allowed(&request);
        let Some(save) = new.save.as_ref().filter(|_| allowed) else {
            return Err(laravel::abort(403));
        };
        let choice = save(request).await?;
        Ok(Json(json!({ "option": choice.define() }))
            .into_response()
            .with_status(201))
    }

    pub(crate) async fn store(&self, mut request: Request) -> laravel::Result<Response> {
        if !self.is_creatable() {
            // A resource that never creates has no create address.
            return Err(laravel::abort(404));
        }
        let Some(create) = self.create.as_ref().filter(|_| self.may_create(&request)) else {
            return Err(laravel::abort(403));
        };
        self.check_files(&request, None)?;
        let fields = self.guarded(CREATE, &request);
        let starts = fields
            .iter()
            .filter_map(|f| Some((f.key.into(), f.start.clone()?)))
            .collect();
        let all = self.fields.iter().map(|f| f.key).collect();
        guard(
            &mut request,
            fields.iter().map(|f| f.key).collect(),
            starts,
            all,
        )?;
        let mut own: Vec<String> = fields.iter().map(|f| f.key.to_owned()).collect();
        let choosers = self.choosers();
        if let Some(attach) = request
            .extension::<crate::relation_manager::AttachParent>()
            .cloned()
        {
            own.extend(crate::chosen::attach(&mut request, choosers, &*attach.0));
        }
        crate::chosen::Known {
            own,
            now: Default::default(),
        }
        .put(&mut request);
        let sent = self.sent_roles(&request)?;
        let (request, visitor) = twice(request);
        let make = create(request).await?;
        // The record and what it links to are written together or not at all.
        let made = connection::<M>()?
            .transaction(async |_| {
                let m = make().await?;
                if let Some((key, sent)) = &sent {
                    let user = M::META.key.get(&m).to_string();
                    crate::rolesfield::save(&visitor, key, &user, sent).await?;
                }
                Ok(m)
            })
            .await;
        let m = match made {
            Ok(m) => m,
            Err(e) => return Err(self.failed(&visitor, CREATE, e).await),
        };
        Ok(Json(json!({ "id": M::META.key.get(&m).to_string() }))
            .into_response()
            .with_status(201))
    }

    pub(crate) async fn edit(&self, key: &str, mut request: Request) -> laravel::Result<Response> {
        let m = self.found(&request, key).await?;
        let Some(update) = self
            .update
            .as_ref()
            .filter(|_| self.may_update(&request, &m))
        else {
            return Err(laravel::abort(403));
        };
        let Some(had) = request
            .header("x-larakit-version")
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
        else {
            return Err(laravel::abort(428));
        };
        self.check_files(&request, Some(&m))?;
        let fields = self.guarded(EDIT, &request);
        let held = |m: &M, roles: &Value| -> Map<String, Value> {
            let own = fields.iter().filter(|f| !f.form.secret());
            own.map(|f| {
                (
                    f.key.into(),
                    if f.roles { roles.clone() } else { f.value(m) },
                )
            })
            .collect()
        };
        let before = held(&m, &self.roles_of(&m).await?);
        let keys = fields.iter().map(|f| f.key).collect();
        let all = self.fields.iter().map(|f| f.key).collect();
        guard(&mut request, keys, before.clone(), all)?;
        let mut own: Vec<String> = fields.iter().map(|f| f.key.to_owned()).collect();
        let choosers = self.choosers();
        if let Some(attach) = request
            .extension::<crate::relation_manager::AttachParent>()
            .cloned()
        {
            own.extend(crate::chosen::attach(&mut request, choosers, &*attach.0));
        }
        crate::chosen::Known {
            own,
            now: crate::chosen::now(&self.fields, &m),
        }
        .put(&mut request);
        let sent = self.sent_roles(&request)?;
        // The rules are asked again inside the lock, with a copy, as the update takes the request.
        let (request, visitor) = twice(request);
        // Validation reads the body, so it must not run while the row is locked.
        let write = update(request).await?;
        let connection = connection::<M>()?;
        let kept = self.kept();
        // The lock keeps other writers out between the check and the write.
        let saved = connection
            .transaction(async |tx| {
                lock_sqlite::<M>(tx).await?;
                let m = self.find(&visitor, key, true).await?;
                if !(self.can_view_record)(&visitor, &m) {
                    return Err(laravel::abort(404));
                }
                if !self.may_update(&visitor, &m) {
                    return Err(laravel::abort(403));
                }
                let roles = self.roles_of(&m).await?;
                let (now, values) = self.state(&visitor, &m, &roles);
                // The kept values are written back, so they must still be the same.
                if now != had || held(&m, &roles) != before {
                    let body = json!({ "message": crate::words::say(&visitor, "server.changed"), "version": now, "values": values });
                    return Ok(Json(body).into_response().with_status(409));
                }
                let had = upload::stored(&kept, &m);
                let m = write(m).await?;
                if let Some((key, sent)) = &sent {
                    let user = M::META.key.get(&m).to_string();
                    crate::rolesfield::save(&visitor, key, &user, sent).await?;
                }
                // Files the record let go of are deleted once the change is saved.
                upload::let_go(had, upload::stored(&kept, &m)).await?;
                Ok(Json(json!({ "id": M::META.key.get(&m).to_string() })).into_response())
            })
            .await;
        match saved {
            Ok(response) => Ok(response),
            Err(e) => Err(self.failed(&visitor, EDIT, e).await),
        }
    }
}

/// The select that a request asks about: a field of the form, or a field of a repeater's rows.
enum Select<'a, M> {
    Own(&'a crate::resource::Field<M>),
    Row(&'a crate::resource::Field<()>),
}

impl<M> Select<'_, M> {
    fn choosing(&self) -> &crate::choice::Choosing {
        match self {
            Select::Own(field) => &field.choosing,
            Select::Row(field) => &field.choosing,
        }
    }
}

fn text(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

/// Reads one key of every row of a repeater's value. A row without the key or with null adds
/// nothing, and a list adds each of its items. Numbers are their text.
fn row_values(value: &Value, key: &str) -> Vec<String> {
    let Some(rows) = value.as_array() else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| row.get(key))
        .flat_map(|v| match v {
            Value::Null => Vec::new(),
            Value::Array(list) => list.iter().map(text).collect(),
            v => vec![text(v)],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::row_values;

    #[test]
    fn row_values_reads_one_key_of_every_row() {
        let rows =
            json!([{"user_id": 2}, {"user_id": "3"}, {}, {"user_id": null}, {"user_id": [4, 5]}]);
        assert_eq!(row_values(&rows, "user_id"), ["2", "3", "4", "5"]);
        assert!(row_values(&json!(null), "user_id").is_empty());
    }
}
