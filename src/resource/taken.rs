use laravel::db::{self, DatabaseError};
use laravel::http::Request;
use laravel::model::Model;
use laravel::validation::InvalidInput;

use super::Resource;
use super::handlers::connection;
use crate::words::say;

/// The columns of the unique index that a write broke, or none when the error is another one, or is of another table,
/// such as one that the application's own code writes to. PostgreSQL and MySQL name the index in the message, and
/// SQLite its columns.
pub(crate) async fn taken_columns<M: Model>(error: &laravel::Error) -> Option<Vec<String>> {
    if !db::is_unique_violation(error) {
        return None;
    }
    let said = error.downcast_ref::<DatabaseError>()?.to_string();
    let table = M::META.table;
    let indexes = connection::<M>().ok()?.schema().indexes(table).await.ok()?;
    let mut found = None;
    for index in indexes {
        if !index.unique && !index.primary || index.columns.is_empty() {
            continue;
        }
        let columns: Vec<_> = index
            .columns
            .iter()
            .map(|c| format!("{table}.{c}"))
            .collect();
        for name in [index.name, columns.join(", ")] {
            // MySQL's message has the value before the index, and a name may begin or end as another does.
            let Some(at) = said.rfind(&name).filter(|_| !name.is_empty()) else {
                continue;
            };
            let place = (at + name.len(), name.len());
            if found.as_ref().is_none_or(|(best, _)| place > *best) {
                found = Some((place, index.columns.clone()));
            }
        }
    }
    found.map(|(_, columns)| columns)
}

impl<M: Model> Resource<M> {
    /// Makes a value that a unique index has already an error of its field, as when the input's rules find it: without
    /// such a rule, or when two people save the same value at once, only the database can tell. The error is of the
    /// form when the visitor sees no field of the index. Any other error stays as it is.
    pub(super) async fn failed(
        &self,
        request: &Request,
        form: &'static str,
        error: laravel::Error,
    ) -> laravel::Error {
        let Some(columns) = taken_columns::<M>(&error).await else {
            return error;
        };
        let text = say(request, "server.taken");
        let mut wrong = InvalidInput::new();
        let mut any = false;
        for field in &self.fields {
            if columns.iter().any(|c| c == field.key) && field.form.seen(form, request) {
                wrong = wrong.with(field.key, text.clone());
                any = true;
            }
        }
        if !any {
            wrong = wrong.with("form", text);
        }
        wrong.into()
    }
}
