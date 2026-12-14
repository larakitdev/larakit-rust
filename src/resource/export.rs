use std::sync::Arc;

use laravel::http::{Download, IntoResponse, Request, Response};
use laravel::model::Model;
use laravel::stream::{BoxStream, try_stream};
use laravel::validation::InvalidInput;
use serde_json::Value;

use super::handlers::all;
use super::{BULK_NAMED, Column, Resource};
use crate::column::cells;
use crate::permission::twice;

/// Escapes a CSV cell per RFC-4180 and neutralizes spreadsheet formula injection.
pub(crate) fn csv_cell(raw: &str) -> String {
    let safe = if raw.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{raw}")
    } else {
        raw.to_owned()
    };
    if safe.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

/// Encodes one RFC-4180 CSV line ending in CRLF.
pub(crate) fn csv_line<'a>(fields: impl IntoIterator<Item = &'a str>) -> String {
    let mut line = fields
        .into_iter()
        .map(csv_cell)
        .collect::<Vec<_>>()
        .join(",");
    line.push_str("\r\n");
    line
}

pub(crate) fn csv_value(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub(crate) fn format_export_cell<M>(col: &Column<M>, value: Option<&Value>) -> String {
    let raw = value.map_or_else(String::new, csv_value);
    if raw.is_empty() {
        return raw;
    }
    col.label_for(&raw).map_or(raw, str::to_owned)
}

pub(crate) fn export_columns<'a, M>(
    columns: &'a [Column<M>],
    request: &Request,
) -> Vec<&'a Column<M>> {
    let asked: Vec<String> = all(request, "columns")
        .into_iter()
        .chain(all(request, "shown"))
        .flat_map(|s| {
            s.split(',')
                .map(|part| part.trim().to_owned())
                .collect::<Vec<_>>()
        })
        .filter(|s| !s.is_empty())
        .collect();
    if asked.is_empty() {
        return columns.iter().collect();
    }
    let out: Vec<&'a Column<M>> = asked
        .iter()
        .filter_map(|key| columns.iter().find(|c| c.key == key))
        .collect();
    if out.is_empty() {
        columns.iter().collect()
    } else {
        out
    }
}

impl<M: Model> Resource<M> {
    /// Enables streaming CSV export at `GET {prefix}/api/{name}/export`.
    pub fn exportable(mut self) -> Self {
        self.exportable = true;
        self
    }

    pub(crate) async fn export(self: Arc<Self>, request: Request) -> laravel::Result<Response> {
        if !self.exportable {
            return Err(laravel::abort(404));
        }
        let mut q = self.filtered_query(&request)?;
        let raw_ids: Vec<String> = all(&request, "ids")
            .into_iter()
            .flat_map(|s| {
                s.split(',')
                    .map(|part| part.trim().to_owned())
                    .collect::<Vec<_>>()
            })
            .filter(|s| !s.is_empty())
            .collect();
        if !raw_ids.is_empty() {
            if raw_ids.len() > BULK_NAMED {
                return Err(InvalidInput::new()
                    .with("ids", "Choose at most 500 records.")
                    .into());
            }
            let keys: Vec<M::Key> = raw_ids
                .iter()
                .filter_map(|id| crate::parse_key(id))
                .collect();
            q = q.filter(M::META.key.is_in(keys));
        }

        let sort_param = all(&request, "sort")
            .into_iter()
            .next()
            .filter(|s| !s.is_empty());
        let (q, backwards) = self.apply_ordering(&request, q, sort_param.as_deref())?;
        let key_order = if backwards {
            M::META.key.desc()
        } else {
            M::META.key.asc()
        };
        let q = q.order_by(key_order);

        let col_keys: Vec<&'static str> = export_columns(&self.columns, &request)
            .into_iter()
            .map(|c| c.key)
            .collect();
        let words = crate::words::of(&request);
        let (_, visitor) = twice(request);
        let me = self.clone();
        let stream: BoxStream<'static, laravel::Result<String>> = Box::pin(try_stream! {
            let selected: Vec<&Column<M>> = col_keys
                .iter()
                .filter_map(|k| me.columns.iter().find(|c| c.key == *k))
                .collect();
            let mut header = String::from("\u{FEFF}");
            let heads: Vec<String> = selected.iter().map(|c| c.label_in(&words)).collect();
            header.push_str(&csv_line(heads.iter().map(String::as_str)));
            yield header;

            let mut page = 1_u64;
            loop {
                let batch = q.clone().for_page(page, 500).get().await?;
                let len = batch.len();
                if len == 0 {
                    break;
                }
                let mut chunk = String::new();
                for m in batch.iter().filter(|m| (me.can_view_record)(&visitor, m)) {
                    let row_cells = cells(&me.columns, m);
                    let values: Vec<String> = selected
                        .iter()
                        .map(|c| format_export_cell(c, row_cells.get(c.key)))
                        .collect();
                    chunk.push_str(&csv_line(values.iter().map(String::as_str)));
                }
                if !chunk.is_empty() {
                    yield chunk;
                }
                if len < 500 {
                    break;
                }
                page += 1;
            }
        });

        Ok(Download::try_stream(format!("{}.csv", self.name), stream)
            .content_type("text/csv; charset=utf-8")
            .into_response())
    }
}
