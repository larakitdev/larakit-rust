//! The roles field: a person's roles in their own form.

use laravel::http::Request;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

use crate::resource::{Field, field};
use crate::roles::{Granted, give_role, role_rows, roles_of, take_role};
use crate::roles_screen::RolesScreen;

/// The roles of the database for this visitor, read before the panel is described, and what each
/// gives: the field shows what someone can do and which role gives it.
#[derive(Clone)]
pub(crate) struct RoleChoices {
    pub(crate) options: Vec<Value>,
    pub(crate) props: Value,
}

/// Gives a person roles in their own form, such as on a users screen. It lists the roles of the
/// database as checkboxes and saves them for the record's key, the same id that the roles' user
/// gives. It needs roles and the [roles screen](crate::Panel::roles_screen), and follows its
/// rules: only someone who may update roles sees it, a role with a permission the visitor lacks
/// can't be ticked or unticked, and nobody can change their own roles.
///
/// The form's input needs no field for it, and `create` and `update` leave it alone.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`RolesField`](crate::RolesField).
pub fn roles_field<M>(label: &'static str) -> Field<M> {
    let mut f = field("checkboxes", "roles", label, |_: &M| Value::Null)
        .multiple()
        .allow_see(mine)
        .allow_change(mine);
    f.roles = true;
    f
}

fn mine(request: &Request) -> bool {
    request
        .extension::<RolesScreen>()
        .is_some_and(|s| s.can_update(request))
}

struct Named {
    name: String,
    label: String,
    permissions: Vec<String>,
}

/// Every role, and whether the visitor may give it.
async fn all(request: &Request) -> laravel::Result<Vec<(Named, bool)>> {
    let mut rows = role_rows(crate::tenancy::tenant_id(request)).await?;
    rows.sort_by(|a, b| a.label.cmp(&b.label).then_with(|| a.name.cmp(&b.name)));
    let screen = request.extension::<RolesScreen>();
    Ok(rows
        .into_iter()
        .map(|r| {
            let yours = screen.is_some_and(|s| s.holds_all(request, &r.permissions));
            let role = Named {
                name: r.name,
                label: r.label,
                permissions: r.permissions,
            };
            (role, yours)
        })
        .collect())
}

/// The options of the field for this visitor. A role they can't give is shown, but off.
///
/// Its props say what each role gives (`grants`), every permission of the panel with its label and
/// group (`permissions`), and the super admins by id (`supers`).
pub(crate) async fn choices(request: &Request) -> RoleChoices {
    let list = all(request).await.unwrap_or_default();
    let screen = request.extension::<RolesScreen>();
    let known = screen.map(|s| s.all_permissions()).unwrap_or_default();
    let grants: serde_json::Map<String, Value> = list
        .iter()
        .map(|(r, _)| {
            let mine: Vec<&String> = r
                .permissions
                .iter()
                .filter(|p| known.iter().any(|k| &k.name == *p))
                .collect();
            (r.name.clone(), json!(mine))
        })
        .collect();
    let permissions: Vec<Value> = known
        .iter()
        .map(|p| json!({ "name": p.name, "label": crate::words::word(request, &p.label), "group": crate::words::word(request, &p.group) }))
        .collect();
    let options = list
        .into_iter()
        .map(|(r, yours)| {
            let mut v = json!({ "value": r.name, "label": r.label });
            if !yours {
                v["disabled"] = json!(true);
                v["description"] = json!(crate::words::say(request, "roles.lockedRole"));
            }
            v
        })
        .collect();
    let supers = screen.map(|s| s.super_ids().to_vec()).unwrap_or_default();
    RoleChoices {
        options,
        props: json!({ "grants": grants, "permissions": permissions, "supers": supers }),
    }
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
    if me.is_some_and(|me| same_person(&me, user)) {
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

fn same_person(a: &str, b: &str) -> bool {
    !a.is_empty() && a.trim().eq_ignore_ascii_case(b.trim())
}
