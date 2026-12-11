use laravel::db::{self, Condition, Driver, IntoExpr};
use laravel::http::Request;
use laravel::model::{Column as ModelColumn, Model};
use serde_json::{Value, json};

use super::{Column, FOUND, Resource};
use crate::column::cells;

const FOLD: [(&str, &str); 14] = [
    ("I", "i"),
    ("İ", "i"),
    ("ı", "i"),
    ("Ç", "c"),
    ("ç", "c"),
    ("Ğ", "g"),
    ("ğ", "g"),
    ("Ö", "o"),
    ("ö", "o"),
    ("Ş", "s"),
    ("ş", "s"),
    ("Ü", "u"),
    ("ü", "u"),
    // The combining dot that some systems leave behind when they lower İ.
    ("\u{307}", ""),
];

pub(crate) fn fold_turkish(text: &str) -> String {
    FOLD.iter()
        .fold(text.to_owned(), |text, (from, to)| text.replace(*from, to))
}

/// The types of model column that search reads: `String` and `Option<String>`.
pub trait Text {}

impl Text for String {}

impl Text for Option<String> {}

/// The condition that a text column contains `text`, ignoring case and Turkish accents.
///
/// SQLite, and PostgreSQL in some locales, ignore case only for English letters. Map Turkish
/// letters to their ASCII equivalents so matching works with or without accents.
pub fn contains<M: Model, T: Text>(column: ModelColumn<M, T>, text: &str) -> Condition {
    let connection = match M::META.connection {
        Some(name) => db::connection(name),
        None => db::default_connection(),
    };
    let Ok(connection) = connection else {
        // The query itself reports the missing connection.
        return column.into_expr().contains(text);
    };
    let driver = connection.driver();
    let quote = match driver {
        Driver::MySql => "`",
        _ => "\"",
    };
    let mut sql = M::META
        .table
        .split('.')
        .chain([column.name()])
        .map(|part| format!("{quote}{}{quote}", part.replace(quote, &quote.repeat(2))))
        .collect::<Vec<_>>()
        .join(".");
    let column = sql.clone();
    let text = fold_turkish(text).to_ascii_lowercase();
    // Only letters that occur in the text matter, so the others cost nothing.
    let mut letters = Vec::new();
    for (from, to) in FOLD {
        // The combining dot follows an i.
        let letter = if to.is_empty() {
            'i'
        } else {
            to.chars().next().unwrap_or('i')
        };
        if text.contains(letter) {
            sql = format!("replace({sql}, '{from}', '{to}')");
            letters.push(letter);
        }
    }
    let exact = db::raw!(db::AssertSqlSafe(sql)).into_expr().contains(&text);
    if driver != Driver::Postgres || letters.is_empty() {
        return exact;
    }
    // A column inside replace(...) can't use an index. So on PostgreSQL the condition starts with
    // an ilike on the column itself, which a pg_trgm index answers. The letters that fold are
    // wildcards there, so it lets through a few rows too many, and the folded match keeps the
    // right ones.
    let mut rough = String::from("%");
    for character in text.chars() {
        if letters.contains(&character) {
            rough.push('%');
            continue;
        }
        if matches!(character, '\\' | '%' | '_') {
            rough.push('\\');
        }
        rough.push(character);
    }
    rough.push('%');
    db::raw!(db::AssertSqlSafe(column)).into_expr().like(rough) & exact
}

impl<M: Model> Resource<M> {
    pub(crate) async fn lookup_records(
        &self,
        request: &Request,
        text: &str,
    ) -> laravel::Result<Option<Value>> {
        if !self.global || !self.visible_to(request) {
            return Ok(None);
        }
        let searched: Vec<&Column<M>> =
            self.columns.iter().filter(|c| c.search.is_some()).collect();
        let found = searched.iter().filter_map(|c| c.search.as_ref());
        let items = (self.query)(request)
            .filter(db::any(found.map(|s| s(text))))
            .order_by(M::META.key.desc())
            .limit(FOUND)
            .get()
            .await?;
        let results: Vec<Value> = items
            .iter()
            .filter(|m| (self.can_view_record)(request, m))
            .map(|m| {
                let shown = cells(&self.columns, m);
                let mut said: Vec<String> = searched
                    .iter()
                    .filter_map(|c| match &shown[c.key] {
                        Value::Null => None,
                        Value::String(s) if s.is_empty() => None,
                        Value::String(s) => Some(s.clone()),
                        other => Some(other.to_string()),
                    })
                    .collect();
                let key = M::META.key.get(m).to_string();
                if said.is_empty() {
                    said.push(format!("#{key}"));
                }
                let title = said.remove(0);
                json!({ "id": key, "title": title, "details": said })
            })
            .collect();
        Ok(Some(
            json!({ "screen": self.name, "label": self.label, "results": results }),
        ))
    }
}
