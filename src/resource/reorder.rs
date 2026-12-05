use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;

use laravel::db::{self, Values};
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::model::{Column as ModelColumn, Model};
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

use super::handlers::{connection, lock_sqlite};
use super::{BULK_NAMED, Resource};
use crate::action::BoxFuture;
use crate::form::is_json;
use crate::permission::twice;

/// Defines a grouping option for a table.
#[derive(Clone, Debug)]
pub struct GroupBy {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) collapsible: bool,
}

impl GroupBy {
    /// Creates a grouping option on column `key` with display `label`.
    pub fn new(key: &'static str, label: &'static str) -> Self {
        Self {
            key,
            label,
            collapsible: false,
        }
    }

    /// Sets whether users may collapse and expand groups.
    pub fn collapsible(mut self, collapsible: bool) -> Self {
        self.collapsible = collapsible;
        self
    }

    pub(crate) fn check(&self, screen: &str) -> Result<(), String> {
        if self.key.is_empty() || self.label.is_empty() {
            return Err(format!(
                "larakit: group {:?} of {screen} needs a key and a label",
                self.key
            ));
        }
        Ok(())
    }

    pub(crate) fn define(&self) -> Value {
        let mut v = json!({ "key": self.key, "label": self.label });
        if self.collapsible {
            v["collapsible"] = json!(true);
        }
        v
    }
}

/// Accepts either a static column name or a typed [`ModelColumn`](laravel::model::Column).
pub trait ColumnName<M> {
    fn column_name(self) -> &'static str;
}

impl<M> ColumnName<M> for &'static str {
    fn column_name(self) -> &'static str {
        self
    }
}

impl<M, T> ColumnName<M> for ModelColumn<M, T> {
    fn column_name(self) -> &'static str {
        self.name()
    }
}

type ReorderFn<M> =
    Arc<dyn Fn(Vec<<M as Model>::Key>) -> BoxFuture<laravel::Result<()>> + Send + Sync>;

pub(crate) struct Reorder<M: Model> {
    pub(crate) column: &'static str,
    pub(crate) save: ReorderFn<M>,
}

#[derive(serde::Deserialize)]
struct ReorderBody {
    ids: Option<Vec<String>>,
}

impl<M: Model> Resource<M> {
    /// Sets the grouping options users can pick on the table.
    pub fn groups(mut self, groups: impl IntoIterator<Item = GroupBy>) -> Self {
        self.groups = groups.into_iter().collect();
        self
    }

    /// Sets the default active group and direction (`"asc"` or `"desc"`).
    pub fn default_group(mut self, key: &'static str, dir: &'static str) -> Self {
        self.default_group = Some((key, dir));
        self
    }

    /// Enables drag-and-drop row reordering backed by `column` in a database transaction.
    pub fn reorderable(mut self, column: impl ColumnName<M>) -> Self {
        let col_name = column.column_name();
        let save: ReorderFn<M> = Arc::new(move |keys| {
            Box::pin(async move {
                let conn = connection::<M>()?;
                let pk = M::META.key.name();
                for (index, key) in keys.into_iter().enumerate() {
                    conn.table(M::META.table)
                        .filter(db::col(pk).eq(key))
                        .update(Values::new().set(col_name, (index + 1) as i64))
                        .await?;
                }
                Ok(())
            })
        });
        self.reorder = Some(Reorder {
            column: col_name,
            save,
        });
        self
    }

    /// Enables drag-and-drop row reordering with a custom async persistence function.
    pub fn reorderable_with<F, Fut>(mut self, column: impl ColumnName<M>, update_order: F) -> Self
    where
        F: Fn(Vec<M::Key>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<()>> + Send + 'static,
    {
        let col_name = column.column_name();
        let update_order = Arc::new(update_order);
        self.reorder = Some(Reorder {
            column: col_name,
            save: Arc::new(move |keys| {
                let update_order = update_order.clone();
                Box::pin(async move { update_order(keys).await })
            }),
        });
        self
    }

    pub(crate) async fn reorder(&self, request: Request) -> laravel::Result<Response> {
        let Some(reorder) = &self.reorder else {
            return Err(laravel::abort(404));
        };
        if !self.allows(&request, "update") {
            return Err(laravel::abort(403));
        }
        if !is_json(&request) {
            return Err(laravel::abort(415));
        }
        let body: ReorderBody = request
            .content()
            .and_then(|b| serde_json::from_slice(b).ok())
            .ok_or_else(|| InvalidInput::new().with("ids", "Choose at least one record."))?;

        let ids = body.ids.unwrap_or_default();
        let wrong = |msg: &str| Err(InvalidInput::new().with("ids", msg).into());
        if ids.is_empty() {
            return wrong("Choose at least one record.");
        }
        if ids.len() > BULK_NAMED {
            return wrong("Choose at most 500 records.");
        }
        let mut seen = HashSet::with_capacity(ids.len());
        let mut keys = Vec::with_capacity(ids.len());
        for id in &ids {
            if !seen.insert(id.as_str()) {
                return wrong("Duplicate IDs are not allowed.");
            }
            let Some(key) = crate::parse_key::<M::Key>(id) else {
                return Err(laravel::abort(404));
            };
            keys.push(key);
        }

        let (_, visitor) = twice(request);
        let save = reorder.save.clone();
        let count = keys.len();

        connection::<M>()?
            .transaction(async |tx| {
                lock_sqlite::<M>(tx).await?;
                let items = (self.query)(&visitor)
                    .filter(M::META.key.is_in(keys.clone()))
                    .lock_for_update()
                    .get()
                    .await?;
                let visible: Vec<M> = items
                    .into_iter()
                    .filter(|m| (self.can_view_record)(&visitor, m))
                    .collect();
                if visible.len() != keys.len() {
                    return Err(laravel::abort(404));
                }
                if !visible.iter().all(|m| (self.can_update)(&visitor, m)) {
                    return Err(laravel::abort(403));
                }
                save(keys).await
            })
            .await?;

        Ok(Json(json!({ "ok": true, "reordered": count })).into_response())
    }
}
