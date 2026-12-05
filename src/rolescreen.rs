//! The Roles screen, where roles are made and given to people.
use std::collections::HashMap;
use std::sync::Arc;

use laravel::db::{self, Driver};
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::routing::{Params, Router};
use laravel::validation::{InvalidInput, Validate};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::permission::Permission;
use crate::roles::{Granted, Role, delete_role, give_role, save_role, take_role};

/// The permission that opens the role screen.
pub(crate) const ROLES: &str = "roles";

/// Where the role screen finds people: a table and its name and detail columns.
#[derive(Clone, Debug)]
pub(crate) struct People {
    pub(crate) table: String,
    pub(crate) name: String,
    pub(crate) detail: String,
}

impl Default for People {
    fn default() -> Self {
        Self {
            table: "users".into(),
            name: "name".into(),
            detail: "email".into(),
        }
    }
}

impl People {
    pub(crate) fn check(&self) -> Result<(), String> {
        for name in [&self.table, &self.name, &self.detail] {
            let mut chars = name.chars();
            let first = chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
            if !first || name.len() > 64 || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(format!(
                    "larakit: Roles::people: {name:?} is not a table or column name"
                ));
            }
        }
        Ok(())
    }
}

/// Someone a role can be given to.
#[derive(Clone, Debug, Serialize)]
struct Person {
    id: String,
    name: String,
    detail: String,
}

/// What the routes of the screen share.
pub(crate) struct Screen {
    pub(crate) permissions: Vec<Permission>,
    pub(crate) people: People,
    pub(crate) super_ids: Vec<&'static str>,
}

/// Names the role a visitor looks at the panel as. It counts only for someone who may use the
/// Roles screen and has every permission of that role; anything else is ignored.
pub(crate) const PREVIEW: &str = "x-larakit-as";

/// Whether the visitor has a permission, so that they may give it.
fn mine(request: &Request, permission: &str) -> bool {
    request
        .extension::<Granted>()
        .is_some_and(|g| g.all || g.names.contains(permission))
}

fn me(request: &Request) -> Option<String> {
    request.extension::<Granted>().and_then(|g| g.id.clone())
}

/// Whether the visitor may use the role screen.
pub(crate) fn open(request: &Request) -> bool {
    mine(request, ROLES)
}

/// The permissions that only let someone look, for the "View only" button.
fn seeing(name: &str) -> bool {
    if name.ends_with(".view") || name.starts_with("widget.") || name == "notifications" {
        return true;
    }
    name.starts_with("page.") && !name.contains(".save") && !name.contains(".action.")
}

fn forbidden() -> laravel::Error {
    laravel::abort(403)
}

fn invalid(field: &str, message: &str) -> laravel::Error {
    InvalidInput::new().with(field, message).into()
}

impl Screen {
    /// What the visitor may do while looking at the panel as a role, or `None` when they may
    /// not. They get exactly that role's permissions, never more than their own.
    pub(crate) async fn preview(&self, own: &Granted, name: &str) -> Option<Granted> {
        let holds = |p: &str| own.all || own.names.contains(p);
        if !holds(ROLES) {
            return None;
        }
        let row = db::query!("SELECT id, label FROM larakit_roles WHERE name = {name}")
            .select_one()
            .await
            .ok()??;
        let (id, label) = (
            row.try_get::<i64>("id").ok()?,
            row.try_get::<String>("label").ok()?,
        );
        let names = permissions_of(id).await.ok()?;
        if !names.iter().all(|n| !self.known(n) || holds(n)) {
            return None;
        }
        let label = if label.is_empty() {
            name.to_owned()
        } else {
            label
        };
        Some(Granted {
            all: false,
            names: Arc::new(names.into_iter().collect()),
            id: own.id.clone(),
            screen: own.screen.clone(),
            preview: Some(Arc::new((name.to_owned(), label))),
        })
    }

    fn known(&self, name: &str) -> bool {
        self.permissions.iter().any(|p| p.name == name)
    }

    /// Whether the visitor has every permission of a role, which they need to change it. A
    /// permission the panel no longer has opens nothing, so it doesn't count.
    pub(crate) fn holds_all(&self, request: &Request, names: &[String]) -> bool {
        names.iter().all(|n| !self.known(n) || mine(request, n))
    }

    /// What a role keeps after the visitor saved it: the permissions they have come from what
    /// they sent, and the others stay as they were. Names the panel doesn't know are dropped.
    fn merged(&self, request: &Request, before: &[String], sent: &[String]) -> Vec<String> {
        self.permissions
            .iter()
            .filter(|p| {
                if mine(request, &p.name) {
                    sent.contains(&p.name)
                } else {
                    before.contains(&p.name)
                }
            })
            .map(|p| p.name.clone())
            .collect()
    }

    async fn list(&self, request: &Request) -> laravel::Result<Response> {
        let rows = db::query!(
            "SELECT r.id, r.name, r.label, (SELECT COUNT(*) FROM larakit_role_users u WHERE u.role_id = r.id) AS users FROM larakit_roles r ORDER BY r.label, r.name"
        )
        .select()
        .await?;
        let mut roles = Vec::with_capacity(rows.len());
        for row in &rows {
            let id: i64 = row.try_get("id")?;
            let names = permissions_of(id).await?;
            roles.push(json!({
                "name": row.try_get::<String>("name")?,
                "label": row.try_get::<String>("label")?,
                "users": row.try_get::<i64>("users")?,
                "yours": self.holds_all(request, &names),
                "permissions": names,
            }));
        }
        let permissions: Vec<_> = self
            .permissions
            .iter()
            .map(|p| {
                json!({ "name": p.name, "label": crate::words::word(request, &p.label), "group": crate::words::word(request, &p.group),
                    "view": seeing(&p.name), "yours": mine(request, &p.name) })
            })
            .collect();
        Ok(Json(json!({ "roles": roles, "permissions": permissions })).into_response())
    }

    async fn create(&self, request: &Request) -> laravel::Result<Response> {
        let Ok(input) = request.json::<RoleInput>() else {
            return Err(laravel::abort(422));
        };
        let label = check(request, &input)?;
        let name = input.name.unwrap_or_default();
        let good = !name.is_empty()
            && name.len() <= 50
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !good {
            return Err(invalid(
                "name",
                &crate::words::say(request, "roles.keyRule"),
            ));
        }
        if role_id(&name).await?.is_some() {
            return Err(invalid("name", "A role has this name already."));
        }
        let permissions = self.merged(request, &[], &input.permissions);
        save_role(&Role {
            name,
            label,
            permissions,
        })
        .await?;
        Ok(
            Json(json!({ "message": crate::words::say(request, "roles.created") }))
                .into_response()
                .with_status(201),
        )
    }

    /// Finds the role of the address and checks that the visitor may change it.
    async fn role(&self, request: &Request, name: &str) -> laravel::Result<Vec<String>> {
        let Some(id) = role_id(name).await? else {
            return Err(laravel::abort(404));
        };
        let names = permissions_of(id).await?;
        if !self.holds_all(request, &names) {
            return Err(forbidden());
        }
        Ok(names)
    }

    async fn update(&self, request: &Request, name: &str) -> laravel::Result<Response> {
        let before = self.role(request, name).await?;
        let Ok(input) = request.json::<RoleInput>() else {
            return Err(laravel::abort(422));
        };
        let label = check(request, &input)?;
        let permissions = self.merged(request, &before, &input.permissions);
        save_role(&Role {
            name: name.into(),
            label,
            permissions,
        })
        .await?;
        Ok(Json(json!({ "message": crate::words::say(request, "roles.saved") })).into_response())
    }

    async fn delete(&self, request: &Request, name: &str) -> laravel::Result<Response> {
        self.role(request, name).await?;
        delete_role(name).await?;
        Ok(Json(json!({ "message": crate::words::say(request, "roles.deleted") })).into_response())
    }

    /// Selects people, with their id as text whatever its type, and `?` for each value.
    fn people_sql(&self, driver: Driver) -> String {
        let (quote, text) = match driver {
            Driver::MySql => ("`", "char(64)"),
            _ => ("\"", "text"),
        };
        let q = |name: &str| format!("{quote}{name}{quote}");
        let p = &self.people;
        format!(
            "select cast({} as {text}) as id, {} as name, {} as detail from {}",
            q("id"),
            q(&p.name),
            q(&p.detail),
            q(&p.table)
        )
    }

    async fn find(&self, request: &Request) -> laravel::Result<Response> {
        let asked: Asked = request.query().await?;
        let text = asked.q.unwrap_or_default().trim().to_owned();
        if text.chars().count() > 100 {
            return Err(invalid(
                "q",
                &crate::words::say(request, "server.searchTooLong"),
            ));
        }
        let connection = db::default_connection()?;
        let driver = connection.driver();
        let mut sql = self.people_sql(driver);
        let mut values = Vec::new();
        if !text.is_empty() {
            let quote = if driver == Driver::MySql { "`" } else { "\"" };
            let (name, a) = fold(
                driver,
                &format!("{quote}{}{quote}", self.people.name),
                &text,
            );
            let (detail, b) = fold(
                driver,
                &format!("{quote}{}{quote}", self.people.detail),
                &text,
            );
            sql = format!("{sql} where ({name}) or ({detail})");
            values.extend(a);
            values.extend(b);
        }
        let quote = if driver == Driver::MySql { "`" } else { "\"" };
        sql = format!("{sql} order by {quote}{}{quote} limit 20", self.people.name);
        let mut query = connection.query(db::sqlx::AssertSqlSafe(placeholders(driver, &sql)));
        for value in values {
            query = query.bind(value);
        }
        let people = people(query.select().await?)?;
        Ok(Json(json!({ "people": people })).into_response())
    }

    /// Finds people by id. The ids are text in the roles' tables, so a number is compared as a
    /// number, and a database that keeps ids as numbers can use its index.
    async fn by_id(&self, ids: &[String]) -> laravel::Result<Vec<Person>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let connection = db::default_connection()?;
        let driver = connection.driver();
        let quote = if driver == Driver::MySql { "`" } else { "\"" };
        let marks = vec!["?"; ids.len()].join(", ");
        let sql = format!(
            "{} where {quote}id{quote} in ({marks})",
            self.people_sql(driver)
        );
        let mut query = connection.query(db::sqlx::AssertSqlSafe(placeholders(driver, &sql)));
        let numbers: Option<Vec<i64>> = ids.iter().map(|id| id.parse().ok()).collect();
        match numbers {
            Some(numbers) => {
                for n in numbers {
                    query = query.bind(n);
                }
            }
            None => {
                for id in ids {
                    query = query.bind(id.clone());
                }
            }
        }
        people(query.select().await?)
    }

    async fn users(&self, request: &Request, name: &str) -> laravel::Result<Response> {
        let Some(id) = role_id(name).await? else {
            return Err(laravel::abort(404));
        };
        let rows = db::query!(
            "SELECT user_id FROM larakit_role_users WHERE role_id = {id} ORDER BY user_id"
        )
        .select()
        .await?;
        let ids = rows
            .iter()
            .map(|row| row.try_get::<String>("user_id"))
            .collect::<laravel::Result<Vec<_>>>()?;
        let found: HashMap<String, Person> = self
            .by_id(&ids)
            .await?
            .into_iter()
            .map(|p| (p.id.clone(), p))
            .collect();
        // Someone who is no longer among the people still has the role, so they are shown by id.
        let mut users: Vec<Person> = ids
            .iter()
            .map(|id| {
                found.get(id).cloned().unwrap_or_else(|| Person {
                    id: id.clone(),
                    name: id.clone(),
                    detail: String::new(),
                })
            })
            .collect();
        users.sort_by_key(|p| p.name.to_lowercase());
        Ok(Json(json!({ "users": users, "you": me(request) })).into_response())
    }

    /// What someone can do and why: whether they are a super admin, and their roles with the
    /// permissions of each.
    async fn person(&self, request: &Request) -> laravel::Result<Response> {
        let who: Who = request.query().await?;
        let user = who.id.as_deref().unwrap_or_default();
        if user.is_empty() {
            return Err(laravel::abort(404));
        }
        let rows = db::query!(
            "SELECT larakit_roles.id, larakit_roles.name, larakit_roles.label FROM larakit_roles JOIN larakit_role_users ON larakit_role_users.role_id = larakit_roles.id WHERE larakit_role_users.user_id = {user} ORDER BY larakit_roles.label, larakit_roles.name"
        )
        .select()
        .await?;
        let mut roles = Vec::with_capacity(rows.len());
        for row in rows {
            let id: i64 = row.try_get("id")?;
            roles.push(json!({
                "name": row.try_get::<String>("name")?,
                "label": row.try_get::<String>("label")?,
                "permissions": permissions_of(id).await?,
            }));
        }
        // A super admin by the list is known for anyone; by a check only for the visitor.
        let granted = request.extension::<Granted>();
        let is_super = self.super_ids.contains(&user)
            || granted.is_some_and(|g| g.all && g.id.as_deref() == Some(user));
        let person = match self.by_id(&[user.to_string()]).await?.into_iter().next() {
            Some(p) => p,
            None if roles.is_empty() && !is_super => return Err(laravel::abort(404)),
            // Someone who is no longer among the people still has their roles, so they are shown by id.
            None => Person {
                id: user.to_string(),
                name: user.to_string(),
                detail: String::new(),
            },
        };
        Ok(Json(json!({ "person": person, "super": is_super, "roles": roles })).into_response())
    }

    /// Checks that the visitor may give or take the role of the address from someone else.
    async fn member(&self, request: &Request, role: &str, user: &str) -> laravel::Result<()> {
        self.role(request, role).await?;
        if user.is_empty() {
            return Err(invalid(
                "user",
                &crate::words::say(request, "roles.chooseSomeone"),
            ));
        }
        if me(request).is_some_and(|me| same_person(&me, user)) {
            return Err(laravel::abort_with(
                laravel::http::StatusCode::FORBIDDEN,
                crate::words::say(request, "roles.ownRoles"),
            ));
        }
        Ok(())
    }

    async fn give(&self, request: &Request, role: &str) -> laravel::Result<Response> {
        let Ok(input) = request.json::<MemberInput>() else {
            return Err(laravel::abort(422));
        };
        let user = input.user.unwrap_or_default();
        self.member(request, role, &user).await?;
        if self.by_id(std::slice::from_ref(&user)).await?.is_empty() {
            return Err(invalid(
                "user",
                &crate::words::say(request, "roles.noPerson"),
            ));
        }
        give_role(&user, role).await?;
        Ok(Json(json!({ "message": crate::words::say(request, "roles.given") })).into_response())
    }

    async fn take(&self, request: &Request, role: &str, user: &str) -> laravel::Result<Response> {
        self.member(request, role, user).await?;
        take_role(user, role).await?;
        Ok(Json(json!({ "message": crate::words::say(request, "roles.taken") })).into_response())
    }
}

#[derive(Deserialize, Validate)]
struct RoleInput {
    name: Option<String>,
    label: Option<String>,
    #[serde(default)]
    permissions: Vec<String>,
}

#[derive(Deserialize, Validate)]
struct MemberInput {
    user: Option<String>,
}

#[laravel::query]
struct Asked {
    q: Option<String>,
}

/// The person of the address `?id=`.
#[laravel::query]
struct Who {
    id: Option<String>,
}

/// Checks what is common to creating and changing a role, and gives the label.
fn check(request: &Request, input: &RoleInput) -> laravel::Result<String> {
    let label = input.label.as_deref().unwrap_or_default().trim().to_owned();
    if label.is_empty() {
        return Err(invalid(
            "label",
            &crate::words::say(request, "roles.needsName"),
        ));
    }
    if label.chars().count() > 100 {
        return Err(invalid(
            "label",
            &crate::words::say(request, "roles.nameTooLong"),
        ));
    }
    if input.permissions.len() > 5000 {
        return Err(laravel::abort(422));
    }
    Ok(label)
}

async fn role_id(name: &str) -> laravel::Result<Option<i64>> {
    let row = db::query!("SELECT id FROM larakit_roles WHERE name = {name}")
        .select_one()
        .await?;
    row.map(|row| row.try_get::<i64>("id")).transpose()
}

pub(crate) async fn permissions_of(id: i64) -> laravel::Result<Vec<String>> {
    let rows = db::query!(
        "SELECT permission FROM larakit_role_permissions WHERE role_id = {id} ORDER BY permission"
    )
    .select()
    .await?;
    rows.iter()
        .map(|row| row.try_get::<String>("permission"))
        .collect()
}

fn people(rows: Vec<db::AnyRow>) -> laravel::Result<Vec<Person>> {
    rows.iter()
        .map(|row| {
            Ok(Person {
                id: row.try_get("id")?,
                name: row.try_get::<Option<String>>("name")?.unwrap_or_default(),
                detail: row.try_get::<Option<String>>("detail")?.unwrap_or_default(),
            })
        })
        .collect()
}

/// Writes PostgreSQL's numbered placeholders in place of `?`. The SQL holds no other `?`: its
/// names are checked and its values are bound.
fn placeholders(driver: Driver, sql: &str) -> String {
    if driver != Driver::Postgres {
        return sql.to_owned();
    }
    let mut out = String::with_capacity(sql.len() + 8);
    let mut n = 0;
    for c in sql.chars() {
        if c == '?' {
            n += 1;
            out.push_str(&format!("${n}"));
        } else {
            out.push(c);
        }
    }
    out
}

/// A condition that a column contains `text`, ignoring case, with `?` for each value. SQLite,
/// and PostgreSQL in some locales, lower only English letters, so the Turkish ones are replaced
/// by hand, as the search of a screen does.
fn fold(driver: Driver, column: &str, text: &str) -> (String, Vec<String>) {
    const FOLD: [(&str, &str); 9] = [
        ("I", "i"),
        ("İ", "i"),
        ("ı", "i"),
        ("Ç", "ç"),
        ("Ğ", "ğ"),
        ("Ö", "ö"),
        ("Ş", "ş"),
        ("Ü", "ü"),
        ("\u{307}", ""),
    ];
    let mut pattern = String::from("%");
    for c in text.chars() {
        if matches!(c, '!' | '%' | '_') {
            pattern.push('!');
        }
        pattern.push(c);
    }
    pattern.push('%');
    for (from, to) in FOLD {
        pattern = pattern.replace(from, to);
    }
    let (mut sql, mut rough) = (column.to_owned(), pattern.clone());
    for (from, to) in FOLD {
        let letter = if to.is_empty() { "i" } else { to };
        if pattern.contains(letter) {
            sql = format!("replace({sql}, '{from}', '{to}')");
            rough = rough.replace(letter, "%");
        }
    }
    let exact = format!("lower({sql}) like lower(?) escape '!'");
    match driver {
        Driver::Postgres if sql == column => {
            (format!("{column} ilike ? escape '!'"), vec![pattern])
        }
        Driver::Postgres => (
            format!("{column} ilike ? escape '!' and {exact}"),
            vec![rough, pattern],
        ),
        _ => (exact, vec![pattern]),
    }
}

/// Adds the routes of the role screen.
pub(crate) fn routes(route: &mut Router, path: &str, screen: Arc<Screen>) {
    let at = format!("{path}/api/roles");
    let s = screen.clone();
    route.get(&at, move |request: Request| {
        let s = s.clone();
        async move {
            if !open(&request) {
                return Err(forbidden());
            }
            s.list(&request).await
        }
    });
    let s = screen.clone();
    route.post(&at, move |request: Request| {
        let s = s.clone();
        async move {
            if !open(&request) {
                return Err(forbidden());
            }
            s.create(&request).await
        }
    });
    let s = screen.clone();
    route.get(&format!("{at}/people"), move |request: Request| {
        let s = s.clone();
        async move {
            if !open(&request) {
                return Err(forbidden());
            }
            s.find(&request).await
        }
    });
    let s = screen.clone();
    route.get(&format!("{at}/person"), move |request: Request| {
        let s = s.clone();
        async move {
            if !open(&request) {
                return Err(forbidden());
            }
            s.person(&request).await
        }
    });
    let s = screen.clone();
    route.put(
        &format!("{at}/{{role}}"),
        move |Params(role): Params<String>, request: Request| {
            let s = s.clone();
            async move {
                if !open(&request) {
                    return Err(forbidden());
                }
                s.update(&request, &role).await
            }
        },
    );
    let s = screen.clone();
    route.delete(
        &format!("{at}/{{role}}"),
        move |Params(role): Params<String>, request: Request| {
            let s = s.clone();
            async move {
                if !open(&request) {
                    return Err(forbidden());
                }
                s.delete(&request, &role).await
            }
        },
    );
    let s = screen.clone();
    route.get(
        &format!("{at}/{{role}}/users"),
        move |Params(role): Params<String>, request: Request| {
            let s = s.clone();
            async move {
                if !open(&request) {
                    return Err(forbidden());
                }
                s.users(&request, &role).await
            }
        },
    );
    let s = screen.clone();
    route.post(
        &format!("{at}/{{role}}/users"),
        move |Params(role): Params<String>, request: Request| {
            let s = s.clone();
            async move {
                if !open(&request) {
                    return Err(forbidden());
                }
                s.give(&request, &role).await
            }
        },
    );
    let s = screen;
    route.delete(
        &format!("{at}/{{role}}/users/{{user}}"),
        move |Params((role, user)): Params<(String, String)>, request: Request| {
            let s = s.clone();
            async move {
                if !open(&request) {
                    return Err(forbidden());
                }
                s.take(&request, &role, &user).await
            }
        },
    );
}

/// Compares ids as a database may: a database that ignores case or trailing spaces would take
/// "7 " for "7", so nobody gets past the rule about their own roles that way.
pub(crate) fn same_person(a: &str, b: &str) -> bool {
    !a.is_empty() && a.trim().eq_ignore_ascii_case(b.trim())
}
