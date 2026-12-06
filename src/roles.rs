//! Roles and their permissions, kept in the database.
use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;

use laravel::db::{self, AnyTransaction};
use laravel::http::Request;
use laravel::validation::InvalidInput;

use crate::action::BoxFuture;
use crate::permission::{Gate, twice};

tokio::task_local! {
    static ACTIVE_TENANT: Option<String>;
}

/// Scopes database role helpers for the duration of a request.
pub(crate) async fn scope_tenant<F: Future>(tenant: Option<String>, f: F) -> F::Output {
    ACTIVE_TENANT.scope(tenant, f).await
}

fn current_tenant() -> Option<String> {
    ACTIVE_TENANT.try_with(|t| t.clone()).ok().flatten()
}

fn normalize_tenant(tenant: Option<&str>) -> Option<&str> {
    tenant.filter(|t| !t.is_empty())
}

type FindUser = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<Option<String>>> + Send + Sync>;
type FindSuper = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<bool>> + Send + Sync>;

/// Keeps roles and their permissions in the database. With it, a visitor may do only what one
/// of their roles gives, and the rules in code still apply. A visitor without a role sees an
/// empty panel. Their tables come with them, in the application's migrations.
#[derive(Clone)]
pub struct Roles {
    user: FindUser,
    super_admin: Option<FindSuper>,
    super_ids: Vec<&'static str>,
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
        }
    }

    /// Roles for the user who is logged in, as [`user_id`](crate::user_id) gives them.
    pub fn logged_in() -> Self {
        Self::new(|request: Request| async move { Ok(crate::user_id(&request).map(str::to_owned)) })
    }

    /// The super admins by id.
    pub(crate) fn super_ids(&self) -> Vec<String> {
        self.super_ids.iter().map(|id| (*id).to_string()).collect()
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

    /// Reads what the visitor was given, once for the request. If it can't be read, nothing is.
    pub(crate) async fn grant(&self, request: Request) -> Request {
        let (request, copy) = twice(request);
        let granted = self.granted(copy).await.unwrap_or_default();
        let mut request = request.into_http();
        request.extensions_mut().insert(granted);
        Request::from_http(request)
    }

    async fn granted(&self, request: Request) -> laravel::Result<Granted> {
        let tenancy_active = request
            .extension::<crate::tenancy::TenancyEnabled>()
            .is_some();
        let tenant = crate::tenancy::tenant_id(&request).map(str::to_owned);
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
        let rows = if tenancy_active {
            let Some(tenant_id) = tenant.filter(|t| !t.is_empty()) else {
                return Ok(Granted::default());
            };
            db::query!(
                "SELECT p.permission FROM larakit_role_permissions p JOIN larakit_role_users u ON u.role_id = p.role_id JOIN larakit_roles r ON r.id = p.role_id WHERE u.user_id = {id} AND r.tenant = {tenant_id}"
            )
            .select()
            .await?
        } else {
            db::query!(
                "SELECT p.permission FROM larakit_role_permissions p JOIN larakit_role_users u ON u.role_id = p.role_id JOIN larakit_roles r ON r.id = p.role_id WHERE u.user_id = {id} AND (r.tenant IS NULL OR r.tenant = '')"
            )
            .select()
            .await?
        };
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
    /// The role the panel is seen as, if any: then `names` are that role's.
    pub(crate) preview: Option<Previewed>,
}

/// The role the panel is seen as.
#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct Previewed {
    pub(crate) role: String,
    pub(crate) label: String,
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
            t.string("name");
            t.string("label");
            t.string("tenant").nullable();
            t.timestamps();
            t.unique(["name", "tenant"]);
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

async fn role_id(
    tx: &mut AnyTransaction<'_>,
    name: &str,
    tenant: Option<&str>,
) -> laravel::Result<Option<i64>> {
    let found = match normalize_tenant(tenant) {
        Some(t) => {
            db::query!(
                tx,
                "SELECT id FROM larakit_roles WHERE name = {name} AND tenant = {t}"
            )
            .select_one()
            .await?
        }
        None => db::query!(
            tx,
            "SELECT id FROM larakit_roles WHERE name = {name} AND (tenant IS NULL OR tenant = '')"
        )
        .select_one()
        .await?,
    };
    found.map(|row| row.try_get::<i64>("id")).transpose()
}

/// Creates a role or replaces its label and permissions, scoped to the active tenant when
/// called inside a tenanted request (or global when tenancy is disabled / outside a request).
pub async fn save_role(role: &Role) -> laravel::Result<()> {
    let tenant = current_tenant();
    save_role_for_tenant(tenant.as_deref(), role).await
}

/// Creates a role or replaces its label and permissions within `tenant` (`None` for global).
pub async fn save_role_for_tenant(tenant: Option<&str>, role: &Role) -> laravel::Result<()> {
    if role.name.is_empty() {
        return Err(InvalidInput::new()
            .with("name", "A role needs a name.")
            .into());
    }
    let tenant = normalize_tenant(tenant).map(str::to_owned);
    let (name, label) = (&role.name, &role.label);
    db::transaction(async |tx| {
        let id = if let Some(existing_id) = role_id(tx, name, tenant.as_deref()).await? {
            db::query!(
                tx,
                "UPDATE larakit_roles SET label = {label} WHERE id = {existing_id}"
            )
            .update()
            .await?;
            existing_id
        } else {
            if let Some(t) = tenant.as_deref() {
                db::query!(
                    tx,
                    "INSERT INTO larakit_roles (name, label, tenant) VALUES ({name}, {label}, {t})"
                )
                .insert()
                .await?;
            } else {
                db::query!(
                    tx,
                    "INSERT INTO larakit_roles (name, label, tenant) VALUES ({name}, {label}, NULL)"
                )
                .insert()
                .await?;
            }
            role_id(tx, name, tenant.as_deref())
                .await?
                .ok_or_else(no_role)?
        };
        db::query!(
            tx,
            "DELETE FROM larakit_role_permissions WHERE role_id = {id}"
        )
        .delete()
        .await?;
        let mut seen = HashSet::new();
        for permission in role.permissions.iter().filter(|p| seen.insert(*p)) {
            db::query!(
                tx,
                "INSERT INTO larakit_role_permissions (role_id, permission) VALUES ({id}, {permission})"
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
    let tenant = current_tenant();
    delete_role_for_tenant(tenant.as_deref(), name).await
}

/// Deletes a role within `tenant` (`None` for global).
pub async fn delete_role_for_tenant(tenant: Option<&str>, name: &str) -> laravel::Result<()> {
    let tenant = normalize_tenant(tenant).map(str::to_owned);
    db::transaction(async |tx| {
        let Some(id) = role_id(tx, name, tenant.as_deref()).await? else {
            return Ok(());
        };
        db::query!(
            tx,
            "DELETE FROM larakit_role_permissions WHERE role_id = {id}"
        )
        .delete()
        .await?;
        db::query!(tx, "DELETE FROM larakit_role_users WHERE role_id = {id}")
            .delete()
            .await?;
        db::query!(tx, "DELETE FROM larakit_roles WHERE id = {id}")
            .delete()
            .await?;
        Ok(())
    })
    .await
}

/// Gives a role to a user. It counts from their next request.
pub async fn give_role(user: &str, role: &str) -> laravel::Result<()> {
    let tenant = current_tenant();
    give_role_for_tenant(tenant.as_deref(), user, role).await
}

/// Gives a role within `tenant` (`None` for global) to a user.
pub async fn give_role_for_tenant(
    tenant: Option<&str>,
    user: &str,
    role: &str,
) -> laravel::Result<()> {
    let tenant = normalize_tenant(tenant).map(str::to_owned);
    db::transaction(async |tx| {
        let Some(id) = role_id(tx, role, tenant.as_deref()).await? else {
            return Err(no_role());
        };
        db::query!(
            tx,
            "INSERT INTO larakit_role_users (role_id, user_id) SELECT r.id, {user} FROM larakit_roles r WHERE r.id = {id} AND NOT EXISTS (SELECT 1 FROM larakit_role_users u WHERE u.role_id = r.id AND u.user_id = {user})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

/// Takes a role from a user. It counts from their next request.
pub async fn take_role(user: &str, role: &str) -> laravel::Result<()> {
    let tenant = current_tenant();
    take_role_for_tenant(tenant.as_deref(), user, role).await
}

/// Takes a role within `tenant` (`None` for global) from a user.
pub async fn take_role_for_tenant(
    tenant: Option<&str>,
    user: &str,
    role: &str,
) -> laravel::Result<()> {
    match normalize_tenant(tenant) {
        Some(t) => {
            db::query!(
                "DELETE FROM larakit_role_users WHERE user_id = {user} AND role_id IN (SELECT id FROM larakit_roles WHERE name = {role} AND tenant = {t})"
            )
            .delete()
            .await?;
        }
        None => {
            db::query!(
                "DELETE FROM larakit_role_users WHERE user_id = {user} AND role_id IN (SELECT id FROM larakit_roles WHERE name = {role} AND (tenant IS NULL OR tenant = ''))"
            )
            .delete()
            .await?;
        }
    }
    Ok(())
}

/// The names of a user's roles.
pub async fn roles_of(user: &str) -> laravel::Result<Vec<String>> {
    let tenant = current_tenant();
    roles_of_for_tenant(tenant.as_deref(), user).await
}

/// The names of a user's roles within `tenant` (`None` for global).
pub async fn roles_of_for_tenant(tenant: Option<&str>, user: &str) -> laravel::Result<Vec<String>> {
    let rows = match normalize_tenant(tenant) {
        Some(t) => {
            db::query!(
                "SELECT r.name FROM larakit_roles r JOIN larakit_role_users u ON u.role_id = r.id WHERE u.user_id = {user} AND r.tenant = {t} ORDER BY r.name"
            )
            .select()
            .await?
        }
        None => {
            db::query!(
                "SELECT r.name FROM larakit_roles r JOIN larakit_role_users u ON u.role_id = r.id WHERE u.user_id = {user} AND (r.tenant IS NULL OR r.tenant = '') ORDER BY r.name"
            )
            .select()
            .await?
        }
    };
    rows.iter()
        .map(|row| row.try_get::<String>("name"))
        .collect()
}

/// Lists all roles and their permissions of the active tenant inside a tenanted request, or the global ones.
pub async fn list_roles() -> laravel::Result<Vec<Role>> {
    let tenant = current_tenant();
    list_roles_for_tenant(tenant.as_deref()).await
}

/// Reads one role and its permissions of the active tenant inside a tenanted request, or a global one.
pub async fn get_role(name: &str) -> laravel::Result<Option<Role>> {
    let tenant = current_tenant();
    get_role_for_tenant(tenant.as_deref(), name).await
}

/// Lists all roles and their permissions within `tenant` (`None` for global).
pub async fn list_roles_for_tenant(tenant: Option<&str>) -> laravel::Result<Vec<Role>> {
    let role_rows = match normalize_tenant(tenant) {
        Some(t) => {
            db::query!(
                "SELECT id, name, label FROM larakit_roles WHERE tenant = {t} ORDER BY name"
            )
            .select()
            .await?
        }
        None => {
            db::query!(
                "SELECT id, name, label FROM larakit_roles WHERE tenant IS NULL OR tenant = '' ORDER BY name"
            )
            .select()
            .await?
        }
    };
    let mut out = Vec::with_capacity(role_rows.len());
    for row in &role_rows {
        let id = row.try_get::<i64>("id")?;
        let name = row.try_get::<String>("name")?;
        let label = row.try_get::<String>("label")?;
        let perm_rows = db::query!(
            "SELECT permission FROM larakit_role_permissions WHERE role_id = {id} ORDER BY permission"
        )
        .select()
        .await?;
        let permissions = perm_rows
            .iter()
            .map(|p| p.try_get::<String>("permission"))
            .collect::<laravel::Result<Vec<_>>>()?;
        out.push(Role {
            name,
            label,
            permissions,
        });
    }
    Ok(out)
}

/// Reads a single role and its permissions within `tenant` (`None` for global).
pub async fn get_role_for_tenant(
    tenant: Option<&str>,
    name: &str,
) -> laravel::Result<Option<Role>> {
    let found = match normalize_tenant(tenant) {
        Some(t) => {
            db::query!(
                "SELECT id, name, label FROM larakit_roles WHERE name = {name} AND tenant = {t}"
            )
            .select_one()
            .await?
        }
        None => {
            db::query!(
                "SELECT id, name, label FROM larakit_roles WHERE name = {name} AND (tenant IS NULL OR tenant = '')"
            )
            .select_one()
            .await?
        }
    };
    let Some(row) = found else {
        return Ok(None);
    };
    let id = row.try_get::<i64>("id")?;
    let name = row.try_get::<String>("name")?;
    let label = row.try_get::<String>("label")?;
    let perm_rows = db::query!(
        "SELECT permission FROM larakit_role_permissions WHERE role_id = {id} ORDER BY permission"
    )
    .select()
    .await?;
    let permissions = perm_rows
        .iter()
        .map(|p| p.try_get::<String>("permission"))
        .collect::<laravel::Result<Vec<_>>>()?;
    Ok(Some(Role {
        name,
        label,
        permissions,
    }))
}

/// A role as the Roles screen lists it, with how many people have it.
pub(crate) struct RoleRow {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) permissions: Vec<String>,
    pub(crate) users: i64,
}

/// The roles of `tenant` (`None` for global), by key.
pub(crate) async fn role_rows(tenant: Option<&str>) -> laravel::Result<Vec<RoleRow>> {
    let rows = match normalize_tenant(tenant) {
        Some(t) => {
            db::query!(
                "SELECT r.id, r.name, r.label, (SELECT COUNT(*) FROM larakit_role_users u WHERE u.role_id = r.id) AS users FROM larakit_roles r WHERE r.tenant = {t} ORDER BY r.name"
            )
            .select()
            .await?
        }
        None => {
            db::query!(
                "SELECT r.id, r.name, r.label, (SELECT COUNT(*) FROM larakit_role_users u WHERE u.role_id = r.id) AS users FROM larakit_roles r WHERE r.tenant IS NULL OR r.tenant = '' ORDER BY r.name"
            )
            .select()
            .await?
        }
    };
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id = row.try_get::<i64>("id")?;
        out.push(RoleRow {
            id,
            name: row.try_get("name")?,
            label: row.try_get("label")?,
            permissions: permissions_of(id).await?,
            users: row.try_get("users")?,
        });
    }
    Ok(out)
}

/// One role of `tenant` (`None` for global) by its id.
pub(crate) async fn role_row(tenant: Option<&str>, id: i64) -> laravel::Result<Option<RoleRow>> {
    Ok(role_rows(tenant).await?.into_iter().find(|r| r.id == id))
}

/// The permissions of a role, by its id.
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

/// Where the session keeps the role whose eyes the panel is seen through. The Roles screen's "See the panel as this
/// role" puts it there (`POST {panel}/preview`), so a reload, a new tab or a plain link sees the panel the same way;
/// ending the preview (`DELETE {panel}/preview`) takes it away.
pub(crate) const PREVIEW_KEY: &str = "larakit.preview";
