use std::future::Future;
use std::sync::Arc;

use laravel::http::Request;
use laravel::model::Model;

use super::{AutoDelete, Resource, handlers::connection, upload};
use crate::action::{Action, Bulk};

impl<M: Model> Resource<M> {
    /// Gives every row a Delete button and the table a bulk Delete, which ask first.
    /// `delete` removes one record, such as `Post::delete`, or a function of yours that also
    /// removes its links. [`Resource::allow_delete`] decides which records may go.
    /// The permission is `{screen}.action.delete`.
    pub fn deletable<F, Fut>(mut self, delete: F) -> Self
    where
        F: Fn(M) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<()>> + Send + 'static,
    {
        self.delete = Some(Arc::new(move |m| Box::pin(delete(m))));
        self
    }

    /// Decides whether a record may be deleted. The default allows it.
    pub fn allow_delete(
        mut self,
        check: impl Fn(&Request, &M) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.may_delete = Some(Arc::new(check));
        self
    }

    /// Builds the auto-delete row and bulk actions unless overridden by user actions named `"delete"`.
    fn build_delete(&self) -> AutoDelete<M> {
        let Some(delete) = self.delete.clone() else {
            return (None, None);
        };
        let rule = self.may_delete.clone();
        let allow = move |r: &Request, m: &M| rule.as_ref().is_none_or(|check| check(r, m));

        let row = (!self.actions.iter().any(|a| a.name == "delete")).then(|| {
            let one = delete.clone();
            let kept = self.kept.clone();
            let mut a = Action::new("delete", "Delete", move |m: M| {
                let one = one.clone();
                let kept = kept.clone();
                async move {
                    connection::<M>()?
                        .transaction(async |_| {
                            let had = upload::stored(kept.get().map_or(&[], |k| k), &m);
                            one(m).await?;
                            upload::let_go(had, Vec::new()).await
                        })
                        .await?;
                    Ok("Deleted.".to_string())
                }
            })
            .confirm("Delete this record? This can't be undone.")
            .danger()
            .icon("trash")
            .authorize(allow.clone());
            a.auto = true;
            a
        });

        let bulk = (!self.bulk.iter().any(|a| a.name == "delete")).then(|| {
            let many = delete;
            let kept = self.kept.clone();
            let mut a = Bulk::new("delete", "Delete", move |items: Vec<M>| {
                let many = many.clone();
                let kept = kept.clone();
                async move {
                    let done = items.len();
                    for m in items {
                        let had = upload::stored(kept.get().map_or(&[], |k| k), &m);
                        many(m).await?;
                        upload::let_go(had, Vec::new()).await?;
                    }
                    Ok(format!("{done} deleted."))
                }
            })
            .confirm("Delete the chosen records? This can't be undone.")
            .danger()
            .icon("trash")
            .authorize(allow);
            a.auto = true;
            a
        });

        (row, bulk)
    }

    /// Resolves and caches the auto-delete actions, deferred from builder configuration.
    pub(crate) fn auto_delete(&self) -> &AutoDelete<M> {
        self.auto_delete.get_or_init(|| self.build_delete())
    }

    /// All row actions, with auto-delete placed last when active.
    pub(crate) fn all_actions(&self) -> impl Iterator<Item = &Action<M>> {
        self.actions.iter().chain(self.auto_delete().0.iter())
    }

    /// All bulk actions, with auto-delete placed last when active.
    pub(crate) fn all_bulk(&self) -> impl Iterator<Item = &Bulk<M>> {
        self.bulk.iter().chain(self.auto_delete().1.iter())
    }
}
