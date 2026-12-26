use std::future::Future;
use std::sync::Arc;

use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::model::Model;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

use super::handlers::{connection, lock_sqlite};
use super::taken::taken_columns;
use super::{Column, RecordRule, Resource};
use crate::action::BoxFuture;
use crate::choice::Choice;
use crate::column::cells;
use crate::form::{is_json, without_nul};
use crate::permission::twice;

type SaveCell<M> = Arc<dyn Fn(M, Value) -> BoxFuture<laravel::Result<M>> + Send + Sync>;

pub(crate) enum EditableKind {
    Toggle,
    Select(Vec<Choice>),
    Text,
    Number,
}

impl EditableKind {
    fn type_name(&self) -> &'static str {
        match self {
            Self::Toggle => "toggle",
            Self::Select(_) => "select",
            Self::Text => "text",
            Self::Number => "number",
        }
    }
}

pub(crate) struct Editable<M> {
    pub(crate) kind: EditableKind,
    pub(crate) save: SaveCell<M>,
    pub(crate) allow: RecordRule<M>,
    pub(crate) has_custom_allow: bool,
}

impl<M> Editable<M> {
    fn new(kind: EditableKind, save: SaveCell<M>) -> Self {
        Self {
            kind,
            save,
            allow: Arc::new(|_, _| true),
            has_custom_allow: false,
        }
    }

    pub(crate) fn icons(&self) -> impl Iterator<Item = &'static str> + '_ {
        let choices = match &self.kind {
            EditableKind::Select(choices) => choices.as_slice(),
            _ => &[],
        };
        choices.iter().map(|c| c.icon).filter(|i| !i.is_empty())
    }

    pub(crate) fn check(&self, column: &str) -> Result<(), String> {
        if let EditableKind::Select(choices) = &self.kind {
            if choices.is_empty() {
                return Err(format!(
                    "larakit: column {column}: editable_select needs at least one choice"
                ));
            }
            let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
            let mut seen = Vec::with_capacity(choices.len());
            for c in choices {
                let def = c.define();
                let val = &def["value"];
                let label = def["label"].as_str().unwrap_or("");
                if !(val.is_string() || val.is_boolean() || val.is_i64() || val.is_u64()) {
                    return Err(format!(
                        "larakit: column {column}: a choice must be text, a whole number, true or false"
                    ));
                }
                let t = text(val);
                if t.is_empty() || label.is_empty() || seen.contains(&t) {
                    return Err(format!(
                        "larakit: column {column}: choice {t:?} needs a label and a value of its own"
                    ));
                }
                seen.push(t);
            }
        }
        Ok(())
    }

    pub(crate) fn define(&self) -> Value {
        let mut v = json!({ "type": self.kind.type_name() });
        if let EditableKind::Select(choices) = &self.kind {
            v["options"] = choices.iter().map(Choice::define).collect();
        }
        v
    }
}

impl<K, M: Send + 'static> Column<M, K> {
    /// Lets users toggle a boolean cell inline on the table.
    pub fn editable_toggle<F, Fut>(mut self, save: F) -> Self
    where
        F: Fn(M, bool) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<M>> + Send + 'static,
    {
        let save = Arc::new(save);
        self.editable = Some(Editable::new(
            EditableKind::Toggle,
            Arc::new(move |m, v| {
                let save = save.clone();
                Box::pin(async move { save(m, v.as_bool().unwrap_or(false)).await })
            }),
        ));
        self
    }

    /// Lets users pick one of `choices` inline on the table.
    pub fn editable_select<F, Fut>(
        mut self,
        choices: impl IntoIterator<Item = Choice>,
        save: F,
    ) -> Self
    where
        F: Fn(M, Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<M>> + Send + 'static,
    {
        let save = Arc::new(save);
        self.editable = Some(Editable::new(
            EditableKind::Select(choices.into_iter().collect()),
            Arc::new(move |m, v| {
                let save = save.clone();
                Box::pin(async move { save(m, v).await })
            }),
        ));
        self
    }

    /// Lets users edit a text cell inline on the table.
    pub fn editable_text<F, Fut>(mut self, save: F) -> Self
    where
        F: Fn(M, String) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<M>> + Send + 'static,
    {
        let save = Arc::new(save);
        self.editable = Some(Editable::new(
            EditableKind::Text,
            Arc::new(move |m, v| {
                let save = save.clone();
                let s = v.as_str().unwrap_or("").to_owned();
                Box::pin(async move { save(m, s).await })
            }),
        ));
        self
    }

    /// Lets users edit a numeric cell inline on the table.
    pub fn editable_number<F, Fut>(mut self, save: F) -> Self
    where
        F: Fn(M, f64) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<M>> + Send + 'static,
    {
        let save = Arc::new(save);
        self.editable = Some(Editable::new(
            EditableKind::Number,
            Arc::new(move |m, v| {
                let save = save.clone();
                let n = v.as_f64().unwrap_or(0.0);
                Box::pin(async move { save(m, n).await })
            }),
        ));
        self
    }

    /// Guards whether `request` may edit this column on record `m`.
    pub fn allow_edit(
        mut self,
        check: impl Fn(&Request, &M) -> bool + Send + Sync + 'static,
    ) -> Self {
        if let Some(editable) = &mut self.editable {
            editable.allow = Arc::new(check);
            editable.has_custom_allow = true;
        } else {
            panic!(
                "larakit: column {}: allow_edit must be called after an editable_* method",
                self.key
            );
        }
        self
    }
}

#[derive(serde::Deserialize)]
struct CellBody {
    column: Option<String>,
    value: Option<Value>,
}

fn validate_cell_value(kind: &EditableKind, value: &Value) -> Result<(), InvalidInput> {
    let bad = |msg: &str| Err(InvalidInput::new().with("value", msg));
    match kind {
        EditableKind::Toggle => {
            if !value.is_boolean() {
                return bad("This must be true or false.");
            }
        }
        EditableKind::Text => {
            if !value.is_string() {
                return bad("This must be text.");
            }
        }
        EditableKind::Number => {
            if !value
                .as_number()
                .and_then(|n| n.as_f64())
                .is_some_and(f64::is_finite)
            {
                return bad("This must be a number.");
            }
        }
        EditableKind::Select(choices) => {
            let offered = choices.iter().any(|c| {
                let def = c.define();
                if def
                    .get("disabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    return false;
                }
                def["value"] == *value
            });
            if !offered {
                return bad("This is not one of the options.");
            }
        }
    }
    Ok(())
}

impl<M: Model> Resource<M> {
    pub(crate) fn has_editable(&self) -> bool {
        self.columns.iter().any(|c| c.editable.is_some())
    }

    pub(crate) async fn patch_cell(
        &self,
        key: &str,
        request: Request,
    ) -> laravel::Result<Response> {
        let m = self.found(&request, key).await?;
        if !self.allows(&request, "update") || !(self.can_update)(&request, &m) {
            return Err(laravel::abort(403));
        }
        if !is_json(&request) {
            return Err(laravel::abort(415));
        }
        let body: CellBody = request
            .content()
            .and_then(|b| serde_json::from_slice(b).ok())
            .ok_or_else(|| InvalidInput::new().with("column", "Invalid JSON body."))?;

        let column_name = body
            .column
            .filter(|s| !s.is_empty())
            .ok_or_else(|| InvalidInput::new().with("column", "Choose a column."))?;
        let mut value = body
            .value
            .ok_or_else(|| InvalidInput::new().with("value", "Provide a value."))?;
        without_nul(&mut value);

        let Some(col) = self.columns.iter().find(|c| c.key == column_name) else {
            return Err(InvalidInput::new()
                .with("column", "This column can't be edited.")
                .into());
        };
        let Some(editable) = &col.editable else {
            return Err(InvalidInput::new()
                .with("column", "This column can't be edited.")
                .into());
        };
        if !(editable.allow)(&request, &m) {
            return Err(laravel::abort(403));
        }
        validate_cell_value(&editable.kind, &value)?;

        let (_, visitor) = twice(request);
        let save = editable.save.clone();
        let allow = editable.allow.clone();
        let col_key = col.key;

        let updated = match connection::<M>()?
            .transaction(async |tx| {
                lock_sqlite::<M>(tx).await?;
                let m = self.find(&visitor, key, true).await?;
                if !(self.can_view_record)(&visitor, &m) {
                    return Err(laravel::abort(404));
                }
                if !self.allows(&visitor, "update") || !(self.can_update)(&visitor, &m) {
                    return Err(laravel::abort(403));
                }
                if !allow(&visitor, &m) {
                    return Err(laravel::abort(403));
                }
                save(m, value).await
            })
            .await
        {
            Ok(m) => m,
            Err(e) if taken_columns::<M>(&e).await.is_some() => {
                return Err(InvalidInput::new()
                    .with("value", crate::words::say(&visitor, "server.taken"))
                    .into());
            }
            Err(e) => return Err(e),
        };

        let row_cells = cells(&self.columns, &updated);
        let cell_value = row_cells.get(col_key).cloned().unwrap_or(Value::Null);
        Ok(Json(json!({ "value": cell_value, "cells": row_cells })).into_response())
    }
}
