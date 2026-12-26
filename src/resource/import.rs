use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

use laravel::db::{self, DatabaseError};
use laravel::http::{IntoResponse, Json, Request, Response, UploadedFile};
use laravel::model::Model;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

use super::Resource;
use crate::action::BoxFuture;
use crate::words::{self, Words};

const MAX_IMPORT_ROWS: usize = 5000;
const MAX_IMPORT_BYTES: u64 = 10 * 1024 * 1024;

/// Defines a column accepted by CSV import.
#[derive(Clone, Debug)]
pub struct ImportColumn {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) required: bool,
}

impl ImportColumn {
    /// Creates an import column mapping `key` (and display header `label`).
    pub fn new(key: &'static str, label: &'static str) -> Self {
        Self {
            key,
            label,
            required: false,
        }
    }

    /// Marks this column as required for every imported row.
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub(crate) fn check(&self, screen: &str) -> Result<(), String> {
        if self.key.is_empty() || self.label.is_empty() {
            return Err(format!(
                "larakit: import column {:?} of {screen} needs a key and a label",
                self.key
            ));
        }
        Ok(())
    }

    pub(crate) fn define(&self) -> Value {
        let mut v = json!({ "key": self.key, "label": self.label });
        if self.required {
            v["required"] = json!(true);
        }
        v
    }
}

pub(crate) type Importer =
    Arc<dyn Fn(BTreeMap<String, String>) -> BoxFuture<laravel::Result<()>> + Send + Sync>;

pub(crate) struct Import {
    pub(crate) columns: Vec<ImportColumn>,
    pub(crate) importer: Importer,
}

#[derive(serde::Deserialize, laravel::validation::Validate)]
#[validate(anyone)]
struct ImportUpload {
    #[validate(required)]
    file: UploadedFile,
}

/// Parses RFC-4180 CSV text into rows of fields.
pub(crate) fn parse_csv(input: &str) -> Result<Vec<Vec<String>>, &'static str> {
    let input = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    if input.trim().is_empty() {
        return Ok(Vec::new());
    }
    let bytes = input.as_bytes();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut i = 0;
    let mut in_quotes = false;
    let mut field_started = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_quotes {
            if b == b'"' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                    field.push('"');
                    i += 2;
                    continue;
                }
                in_quotes = false;
                i += 1;
                continue;
            }
            // Advance one UTF-8 char at a time inside quotes.
            let ch = input[i..]
                .chars()
                .next()
                .ok_or("Invalid UTF-8 sequence in CSV.")?;
            field.push(ch);
            i += ch.len_utf8();
            continue;
        }

        if !field_started && b == b'"' {
            in_quotes = true;
            field_started = true;
            i += 1;
            continue;
        }
        if b == b',' {
            row.push(std::mem::take(&mut field));
            field_started = false;
            i += 1;
            continue;
        }
        if b == b'\r' || b == b'\n' {
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            field_started = false;
            if b == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        let ch = input[i..]
            .chars()
            .next()
            .ok_or("Invalid UTF-8 sequence in CSV.")?;
        field.push(ch);
        field_started = true;
        i += ch.len_utf8();
    }

    if in_quotes {
        return Err("Invalid CSV format: unclosed quoted field.");
    }
    if field_started || !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }

    Ok(rows)
}

impl<M: Model> Resource<M> {
    /// Enables multipart CSV import at `POST {prefix}/api/{name}/import`.
    pub fn importable<F, Fut>(
        mut self,
        columns: impl IntoIterator<Item = ImportColumn>,
        importer: F,
    ) -> Self
    where
        F: Fn(BTreeMap<String, String>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<()>> + Send + 'static,
    {
        let importer = Arc::new(importer);
        self.import = Some(Import {
            columns: columns.into_iter().collect(),
            importer: Arc::new(move |row| {
                let importer = importer.clone();
                Box::pin(async move { importer(row).await })
            }),
        });
        self
    }

    pub(crate) async fn import(&self, request: Request) -> laravel::Result<Response> {
        let Some(import) = self.import.as_ref().filter(|_| self.is_creatable()) else {
            return Err(laravel::abort(404));
        };
        if !self.allows(&request, "create") || !(self.can_create)(&request) {
            return Err(laravel::abort(403));
        }

        let words = words::of(&request);
        let upload: ImportUpload = request.validate().await?;
        if upload.file.size() > MAX_IMPORT_BYTES {
            return Err(InvalidInput::new()
                .with("file", "The file may be at most 10 MB.")
                .into());
        }
        let bytes =
            upload.file.bytes().await.map_err(|e| {
                InvalidInput::new().with("file", format!("Could not read file: {e}"))
            })?;
        let text = String::from_utf8(bytes)
            .map_err(|_| InvalidInput::new().with("file", "The CSV file must be valid UTF-8."))?;

        // No database keeps a NUL in a text, and PostgreSQL refuses it.
        let text = text.replace('\0', "");

        let mut rows = parse_csv(&text).map_err(|msg| InvalidInput::new().with("file", msg))?;
        if rows.is_empty() {
            return Err(InvalidInput::new()
                .with("file", "The CSV file is empty.")
                .into());
        }

        let headers: Vec<String> = rows
            .remove(0)
            .into_iter()
            .map(|h| h.trim().to_owned())
            .collect();
        if rows.len() > MAX_IMPORT_ROWS {
            return Err(InvalidInput::new()
                .with("file", "CSV cannot have more than 5000 rows.")
                .into());
        }

        let mut mapping: Vec<(&ImportColumn, Option<usize>)> =
            Vec::with_capacity(import.columns.len());
        for col in &import.columns {
            let idx = headers
                .iter()
                .position(|h| h.eq_ignore_ascii_case(col.key) || h.eq_ignore_ascii_case(col.label));
            if col.required && idx.is_none() {
                return Err(InvalidInput::new()
                    .with("file", format!("Missing required column: {}", col.label))
                    .into());
            }
            mapping.push((col, idx));
        }

        let mut imported = 0_usize;
        let mut failed = 0_usize;
        let mut errors: Vec<Value> = Vec::new();

        for (i, raw_row) in rows.into_iter().enumerate() {
            let row_num = i + 1;
            let mut map = BTreeMap::new();
            let mut missing_required: Option<&ImportColumn> = None;

            for &(col, idx) in &mapping {
                let val = idx
                    .and_then(|pos| raw_row.get(pos))
                    .map(|s| s.trim().to_owned())
                    .unwrap_or_default();
                if col.required && val.is_empty() && missing_required.is_none() {
                    missing_required = Some(col);
                }
                map.insert(col.key.to_owned(), val);
            }

            if let Some(col) = missing_required {
                failed += 1;
                errors.push(json!({
                    "row": row_num,
                    "column": col.key,
                    "message": format!("{} is required.", col.label),
                }));
                continue;
            }

            match (import.importer)(map).await {
                Ok(()) => imported += 1,
                Err(err) => {
                    failed += 1;
                    errors.push(json!({
                        "row": row_num,
                        "message": row_message(&words, err),
                    }));
                }
            }
        }

        Ok(Json(json!({
            "imported": imported,
            "failed": failed,
            "errors": errors,
        }))
        .into_response())
    }
}

/// What a row that was not imported says. The database's own words, with its tables, are not for the visitor, so they
/// go to the log.
fn row_message(words: &Words, error: laravel::Error) -> String {
    if error.downcast_ref::<DatabaseError>().is_none() {
        return error.to_string();
    }
    if db::is_unique_violation(&error) {
        return words.say("server.taken", &[]);
    }
    laravel::report(error);
    words.say("page.wentWrong", &[])
}
