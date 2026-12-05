//! Roles and their permissions, kept in the database.
use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;

use laravel::db::{self, AnyTransaction};
use laravel::http::Request;
use laravel::validation::InvalidInput;

use crate::action::BoxFuture;
use crate::permission::{Gate, twice};
use crate::rolescreen::{People, Screen};

type FindUser = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<Option<String>>> + Send + Sync>;
type FindSuper = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<bool>> + Send + Sync>;

/// Keeps roles and their permissions in the database. With it, a visitor may do only what one
/// of their roles gives, and the rules in code still apply. A visitor without a role sees an
/// empty panel. Their tables come with them, in the application's migrations.
#[derive(Clone)]
pub struct Roles {
    user: FindUser,
    super_admin: Option<FindSuper>,
    /// The super admins by id, so that the Roles screen can tell them for anyone.
    pub(crate) super_ids: Vec<&'static str>,
    pub(crate) screen: bool,
    pub(crate) people: People,
}

impl Roles {
    /// `user` gives the visitor's id, as kept with their roles. `None` is nobody, who gets nothing.
    pub fn new<F>(user: impl Fn(Request) -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = laravel::Result<Option<String>>> + Send + 'static,
    {
        Self {
            user: Arc::new(move |request| Box::pin(user(request))),
            super_admin: None,
            super_ids: Vec::new(),
            screen: false,
            people: People::default(),
        }
    }

    /// Roles for the user who is logged in, as [`user_id`](crate::user_id) gives them.
    pub fn logged_in() -> Self {
        Self::new(|request: Request| async move { Ok(crate::user_id(&request).map(str::to_owned)) })
    }

    /// Users who may do everything, by id. It adds to [`Roles::super_admin`], which can be used too.
    pub fn super_admins<const N: usize>(mut self, ids: [&'static str; N]) -> Self {
        self.super_ids.extend(ids);
        self
    }

    /// Says who may do everything. It comes from code, never from the database.
    /// The rules in code still apply to them.
    pub fn super_admin<F>(mut self, check: impl Fn(Request) -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = laravel::Result<bool>> + Send + 'static,
    {
        self.super_admin = Some(Arc::new(move |request| Box::pin(check(request))));
        self
    }

    /// Puts a Roles screen in the menu, where roles are made and given to people. It needs the
    /// `roles` permission; super admins always have it.
    pub fn screen(mut self) -> Self {
        self.screen = true;
        self
    }

    /// Where the role screen finds people: a table, the column with a person's name, and the
    /// column shown under it. The default is Laravel's `users` table, with `name` and `email`.
    /// The table's `id` is the one that the roles' user gives.
    pub fn people(mut self, table: &str, name: &str, detail: &str) -> Self {
        self.people = People {
            table: table.into(),
            name: name.into(),
            detail: detail.into(),
        };
        self
    }

    /// Reads what the visitor was given, once for the request. If it can't be read, nothing is.
    pub(crate) async fn grant(&self, request: Request, screen: Option<Arc<Screen>>) -> Request {
        let (request, copy) = twice(request);
        let as_role = copy
            .header(crate::rolescreen::PREVIEW)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        let mut granted = self.granted(copy).await.unwrap_or_default();
        granted.screen = screen;
        if let (Some(name), Some(screen)) = (as_role, granted.screen.clone())
            && let Some(preview) = screen.preview(&granted, &name).await
        {
            granted = preview;
        }
        let mut request = request.into_http();
        request.extensions_mut().insert(granted);
        Request::from_http(request)
    }

    async fn granted(&self, request: Request) -> laravel::Result<Granted> {
        let (request, copy) = twice(request);
        let id = (self.user)(copy).await?.filter(|id| !id.is_empty());
        let listed = id.as_deref().is_some_and(|id| self.super_ids.contains(&id));
        if listed
            || match &self.super_admin {
                Some(check) => check(request).await?,
                None => false,
            }
        {
            return Ok(Granted {
                all: true,
                id,
                ..Granted::default()
            });
        }
        let Some(id) = id else {
            return Ok(Granted::default());
        };
        let rows = db::query!(
            "SELECT p.permission FROM larakit_role_permissions p JOIN larakit_role_users u ON u.role_id = p.role_id WHERE u.user_id = {id}"
        )
        .select()
        .await?;
        let names = rows
            .iter()
            .map(|row| row.try_get::<String>("permission"))
            .collect::<laravel::Result<HashSet<_>>>()?;
        Ok(Granted {
            names: Arc::new(names),
            id: Some(id),
            ..Granted::default()
        })
    }

    /// Answers for a request that went through the panel. Anything else gets nothing.
    pub(crate) fn gate() -> Gate {
        Some(Arc::new(|request: &Request, permission: &str| {
            request
                .extension::<Granted>()
                .is_some_and(|g| g.all || g.names.contains(permission))
        }))
    }
}

/// What one visitor may do, and who they are.
#[derive(Clone, Default)]
pub(crate) struct Granted {
    pub(crate) all: bool,
    pub(crate) names: Arc<HashSet<String>>,
    pub(crate) id: Option<String>,
    /// The panel's Roles screen, for the roles field.
    pub(crate) screen: Option<Arc<Screen>>,
    /// The role the visitor looks at the panel as, by name and label. Nothing is saved then.
    pub(crate) preview: Option<Arc<(String, String)>>,
}

/// A named set of permissions.
#[derive(Clone, Debug, Default)]
pub struct Role {
    pub name: String,
    pub label: String,
    pub permissions: Vec<String>,
}

/// Creates the tables of [`Roles`].
pub(crate) async fn migrate_roles(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("larakit_roles", |t| {
            t.id();
            t.string("name").unique();
            t.string("label");
            t.string("tenant").nullable();
            t.timestamps();
        })
        .await?;
    tx.schema()
        .create("larakit_role_permissions", |t| {
            t.foreign_id("role_id")
                .references("larakit_roles")
                .cascade_on_delete();
            t.string("permission");
            t.unique(["role_id", "permission"]);
        })
        .await?;
    tx.schema()
        .create("larakit_role_users", |t| {
            t.foreign_id("role_id")
                .references("larakit_roles")
                .cascade_on_delete();
            t.string("user_id").index();
            t.unique(["role_id", "user_id"]);
        })
        .await?;
    Ok(())
}

fn no_role() -> laravel::Error {
    InvalidInput::new()
        .with("role", "There is no such role.")
        .into()
}

async fn exists(tx: &mut AnyTransaction<'_>, name: &str) -> laravel::Result<bool> {
    let found = db::query!(tx, "SELECT id FROM larakit_roles WHERE name = {name}")
        .select_one()
        .await?;
    Ok(found.is_some())
}

/// Creates a role or replaces its label and permissions.
pub async fn save_role(role: &Role) -> laravel::Result<()> {
    if role.name.is_empty() {
        return Err(InvalidInput::new()
            .with("name", "A role needs a name.")
            .into());
    }
    let (name, label) = (&role.name, &role.label);
    db::transaction(async |tx| {
            if exists(tx, name).await? {
                db::query!(tx, "UPDATE larakit_roles SET label = {label} WHERE name = {name}")
                    .update()
                    .await?;
            } else {
                db::query!(tx, "INSERT INTO larakit_roles (name, label) VALUES ({name}, {label})")
                    .insert()
                    .await?;
            }
            db::query!(
                tx,
                "DELETE FROM larakit_role_permissions WHERE role_id IN (SELECT id FROM larakit_roles WHERE name = {name})"
            )
            .delete()
            .await?;
            let mut seen = HashSet::new();
            for permission in role.permissions.iter().filter(|p| seen.insert(*p)) {
                db::query!(
                    tx,
                    "INSERT INTO larakit_role_permissions (role_id, permission) SELECT id, {permission} FROM larakit_roles WHERE name = {name}"
                )
                .insert()
                .await?;
            }
            Ok(())
        })
        .await
}

/// Deletes a role. The people who had it lose what it gave.
pub async fn delete_role(name: &str) -> laravel::Result<()> {
    db::transaction(async |tx| {
            db::query!(
                tx,
                "DELETE FROM larakit_role_permissions WHERE role_id IN (SELECT id FROM larakit_roles WHERE name = {name})"
            )
            .delete()
            .await?;
            db::query!(
                tx,
                "DELETE FROM larakit_role_users WHERE role_id IN (SELECT id FROM larakit_roles WHERE name = {name})"
            )
            .delete()
            .await?;
            db::query!(tx, "DELETE FROM larakit_roles WHERE name = {name}")
                .delete()
                .await?;
            Ok(())
        })
        .await
}

/// Gives a role to a user. It counts from their next request.
pub async fn give_role(user: &str, role: &str) -> laravel::Result<()> {
    db::transaction(async |tx| {
            if !exists(tx, role).await? {
                return Err(no_role());
            }
            db::query!(
                tx,
                "INSERT INTO larakit_role_users (role_id, user_id) SELECT r.id, {user} FROM larakit_roles r WHERE r.name = {role} AND NOT EXISTS (SELECT 1 FROM larakit_role_users u WHERE u.role_id = r.id AND u.user_id = {user})"
            )
            .insert()
            .await?;
            Ok(())
        })
        .await
}

/// Takes a role from a user. It counts from their next request.
pub async fn take_role(user: &str, role: &str) -> laravel::Result<()> {
    db::query!(
        "DELETE FROM larakit_role_users WHERE user_id = {user} AND role_id IN (SELECT id FROM larakit_roles WHERE name = {role})"
    )
    .delete()
    .await?;
    Ok(())
}

/// The names of a user's roles.
pub async fn roles_of(user: &str) -> laravel::Result<Vec<String>> {
    let rows = db::query!(
        "SELECT r.name FROM larakit_roles r JOIN larakit_role_users u ON u.role_id = r.id WHERE u.user_id = {user} ORDER BY r.name"
    )
    .select()
    .await?;
    rows.iter()
        .map(|row| row.try_get::<String>("name"))
        .collect()
}
