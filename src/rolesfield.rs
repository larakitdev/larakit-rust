//! The roles field: a person's roles in their own form.

use laravel::db;
use laravel::http::Request;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

use crate::resource::{Field, field};
use crate::roles::{Granted, give_role, roles_of, take_role};

/// The roles of the database for this visitor, read before the panel is described.
#[derive(Clone)]
pub(crate) struct RoleChoices(pub(crate) Vec<Value>);

/// Gives a person roles in their own form, such as on a users screen. It lists the roles of the
/// database as checkboxes and saves them for the record's key, the same id that the roles' user
/// gives. It needs roles with [`Roles::screen`](crate::Roles::screen), and follows the rules of
/// the Roles screen: only someone with the `roles` permission sees it, a role with a permission
/// the visitor lacks can't be ticked or unticked, and nobody can change their own roles.
///
/// The form's input needs no field for it, and `create` and `update` leave it alone.
pub fn roles_field<M>(label: &'static str) -> Field<M> {
    let mut f = field("checkboxes", "roles", label, |_: &M| Value::Null)
        .multiple()
        .allow_see(mine)
        .allow_change(mine);
    f.roles = true;
    f
}

fn mine(request: &Request) -> bool {
    crate::rolescreen::open(request)
}

struct Named {
    id: i64,
    name: String,
    label: String,
}

/// Every role, and whether the visitor may give it.
async fn all(request: &Request) -> laravel::Result<Vec<(Named, bool)>> {
    let rows = db::query!("SELECT id, name, label FROM larakit_roles ORDER BY label, name")
        .select()
        .await?;
    let screen = request
        .extension::<Granted>()
        .and_then(|g| g.screen.clone());
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let role = Named {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            label: row.try_get("label")?,
        };
        let yours = match &screen {
            Some(screen) => {
                let names = crate::rolescreen::permissions_of(role.id).await?;
                screen.holds_all(request, &names)
            }
            None => false,
        };
        out.push((role, yours));
    }
    Ok(out)
}

/// The options of the field for this visitor. A role they can't give is shown, but off.
pub(crate) async fn choices(request: &Request) -> RoleChoices {
    let list = all(request).await.unwrap_or_default();
    RoleChoices(
        list.into_iter()
            .map(|(r, yours)| {
                let mut v = json!({ "value": r.name, "label": r.label });
                if !yours {
                    v["disabled"] = json!(true);
                    v["description"] = json!(crate::words::say(request, "roles.lockedRole"));
                }
                v
            })
            .collect(),
    )
}

/// The roles of the person with this key, as the form shows them.
pub(crate) async fn value(user: &str) -> laravel::Result<Value> {
    Ok(json!(roles_of(user).await?))
}

/// What the form sent for the field: `None` leaves the roles as they are.
pub(crate) fn sent(
    request: &Request,
    body: &Value,
    key: &str,
) -> laravel::Result<Option<Vec<String>>> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone())
            .map(Some)
            .map_err(|_| invalid(key, &crate::words::say(request, "roles.chooseFromList"))),
    }
}

/// Gives the person the roles that were sent, as far as the visitor may.
pub(crate) async fn save(
    request: &Request,
    key: &str,
    user: &str,
    sent: &[String],
) -> laravel::Result<()> {
    let roles = all(request).await?;
    let before = roles_of(user).await?;
    let (mut give, mut take) = (Vec::new(), Vec::new());
    for (role, yours) in &roles {
        let (had, has) = (before.contains(&role.name), sent.contains(&role.name));
        // A role the visitor can't give stays as it was.
        if *yours && has != had {
            if has {
                give.push(role.name.as_str());
            } else {
                take.push(role.name.as_str());
            }
        }
    }
    if give.is_empty() && take.is_empty() {
        return Ok(());
    }
    let me = request.extension::<Granted>().and_then(|g| g.id.clone());
    if me.is_some_and(|me| crate::rolescreen::same_person(&me, user)) {
        return Err(invalid(key, &crate::words::say(request, "roles.ownRoles")));
    }
    for name in give {
        give_role(user, name).await?;
    }
    for name in take {
        take_role(user, name).await?;
    }
    Ok(())
}

fn invalid(field: &str, message: &str) -> laravel::Error {
    InvalidInput::new().with(field, message).into()
}
