use laravel::http::Request;
use laravel::model::Model;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

use super::handlers::{connection, lock_sqlite};
use super::{BULK_LIMIT, BULK_NAMED, Resource};

#[laravel::input]
#[validate(anyone)]
struct Chosen {
    ids: Option<Vec<String>>,
    /// Every record that the search and filters of the address find.
    all: Option<bool>,
}

impl<M: Model> Resource<M> {
    /// The permission of a bulk action, after the screen's name. One that has a single action
    /// of the same name, such as delete, shares its permission.
    pub(crate) fn bulk_permission(&self, name: &str) -> String {
        match self.all_actions().any(|a| a.name == name) {
            true => format!("action.{name}"),
            false => format!("bulk.{name}"),
        }
    }

    /// Runs an action on several records: all of it happens or nothing.
    pub(crate) async fn run_bulk(&self, name: &str, request: Request) -> laravel::Result<Value> {
        let Some(action) = self.all_bulk().find(|a| a.name == name) else {
            return Err(laravel::abort(404));
        };
        if !self.allows(&request, &self.bulk_permission(name)) {
            return Err(laravel::abort(403));
        }
        let wrong = |text: &str| Err(InvalidInput::new().with("ids", text).into());
        let chosen: Chosen = request.validate().await?;
        let (ids, every) = (
            chosen.ids.unwrap_or_default(),
            chosen.all.unwrap_or_default(),
        );
        if !every && ids.is_empty() {
            return wrong(&crate::words::say(&request, "server.chooseRecord"));
        }
        if ids.len() > BULK_NAMED {
            return wrong(&crate::words::say(&request, "server.chooseAtMost"));
        }
        let q = if every {
            self.narrow(&request, (self.query)(&request))?
        } else {
            let keys: Vec<M::Key> = ids.iter().filter_map(|id| crate::parse_key(id)).collect();
            (self.query)(&request).filter(M::META.key.is_in(keys))
        };
        // The lock keeps others from changing the records in between.
        let q = q
            .order_by(M::META.key.asc())
            .lock_for_update()
            .limit(BULK_LIMIT as u64 + 1);
        connection::<M>()?
            .transaction(async |tx| {
                lock_sqlite::<M>(tx).await?;
                let items = q.get().await?;
                if items.is_empty() {
                    return Err(laravel::abort(404));
                }
                if items.len() > BULK_LIMIT {
                    return wrong(&crate::words::say(&request, "server.tooManyRecords"));
                }
                // Records the visitor may not see are left out as if they were not there.
                let items: Vec<M> = items
                    .into_iter()
                    .filter(|m| (self.can_view_record)(&request, m))
                    .collect();
                if items.is_empty() {
                    return Err(laravel::abort(404));
                }
                let found = items.len();
                let items: Vec<M> = items
                    .into_iter()
                    .filter(|m| action.allowed(&request, m))
                    .collect();
                if items.is_empty() {
                    return Err(laravel::abort(403));
                }
                let done = items.len();
                let message = action.run_with_request(&request, items).await?;
                Ok(json!({ "message": crate::words::word(&request, &message), "done": done, "skipped": found - done }))
            })
            .await
    }
}
