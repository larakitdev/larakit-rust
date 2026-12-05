use std::sync::Arc;

use laravel::db::{self, Builder, Condition, IntoExpr};
use laravel::http::Request;
use laravel::model::{Column as ModelColumn, ComparableTo, Model};
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan, tz::TimeZone};
use laravel::validation::InvalidInput;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::choice::{ASKED, Choice, Remote, nothing, select_from};
use crate::resource::{Field, field};

type Apply = Arc<dyn Fn(&[String]) -> Condition + Send + Sync>;

/// Limits a table to some records.
pub struct Filter {
    pub(crate) field: Field<()>,
    apply: Apply,
}

fn make(
    kind: &'static str,
    name: &'static str,
    label: &'static str,
    apply: impl Fn(&[String]) -> Condition + Send + Sync + 'static,
) -> Filter {
    Filter {
        field: field(kind, name, label, nothing),
        apply: Arc::new(apply),
    }
}

/// Reads texts as values of a column. A text that can't be one is in no record.
fn values<T: DeserializeOwned>(texts: &[String]) -> Vec<T> {
    texts.iter().filter_map(|v| crate::parse_key(v)).collect()
}

/// Keeps the records whose column has the chosen value:
/// `select_filter("status", "Status", Post::status, [Choice::new("draft", "Draft")])`.
pub fn select_filter<M, T>(
    name: &'static str,
    label: &'static str,
    column: ModelColumn<M, T>,
    choices: impl IntoIterator<Item = Choice>,
) -> Filter
where
    M: 'static,
    T: DeserializeOwned + ComparableTo<T> + 'static,
{
    let mut made = make("select", name, label, move |v| column.is_in(values::<T>(v)));
    made.field = made.field.choices(choices).clearable();
    made
}

/// Keeps the records that belong to a chosen record of `R`, such as an author:
/// `select_filter_from("author", "Author", Post::user_id, User::query, User::name)`.
/// `query` limits the records to choose from.
pub fn select_filter_from<M, T, R: Model>(
    name: &'static str,
    label: &'static str,
    column: ModelColumn<M, T>,
    query: impl Fn() -> Builder<R> + Send + Sync + 'static,
    shown: ModelColumn<R, String>,
) -> Filter
where
    M: 'static,
    T: DeserializeOwned + ComparableTo<T> + 'static,
{
    Filter {
        field: select_from(name, label, query, shown, nothing).clearable(),
        apply: Arc::new(move |v| column.is_in(values::<T>(v))),
    }
}

/// Lets users choose "yes" or "no", each with a condition of its own:
/// `yes_no_filter("tags", "Tags", || Post::tags.is_not_null(), || Post::tags.is_null())`.
pub fn yes_no_filter(
    name: &'static str,
    label: &'static str,
    yes: impl Fn() -> Condition + Send + Sync + 'static,
    no: impl Fn() -> Condition + Send + Sync + 'static,
) -> Filter {
    make("select", name, label, move |v| {
        if v[0] == "yes" { yes() } else { no() }
    })
    .labels("Yes", "No")
}

/// Keeps the records whose column has a value, or the ones without. The column may be null:
/// `empty_filter("tags", "Tags", Post::tags)`.
pub fn empty_filter<M: 'static, T: 'static>(
    name: &'static str,
    label: &'static str,
    column: ModelColumn<M, T>,
) -> Filter {
    yes_no_filter(
        name,
        label,
        move || column.expr().is_not_null(),
        move || column.expr().is_null(),
    )
}

/// Keeps the records that the condition chooses, while it is on.
pub fn toggle_filter(
    name: &'static str,
    label: &'static str,
    condition: impl Fn() -> Condition + Send + Sync + 'static,
) -> Filter {
    make("toggle", name, label, move |_| condition())
}

/// Lets users choose values. The condition decides which records they keep.
pub fn custom_filter(
    name: &'static str,
    label: &'static str,
    choices: impl IntoIterator<Item = Choice>,
    condition: impl Fn(&[String]) -> Condition + Send + Sync + 'static,
) -> Filter {
    let mut made = make("select", name, label, condition);
    made.field = made.field.choices(choices).clearable();
    made
}

/// Keeps the records whose column is between two days, both included. Days start at midnight UTC.
/// Either day may be left out.
pub fn date_filter<M: 'static, T: 'static>(
    name: &'static str,
    label: &'static str,
    column: ModelColumn<M, T>,
) -> Filter
where
    Timestamp: ComparableTo<T> + IntoExpr,
{
    let at = |day: Date| {
        day.to_zoned_datetime(TimeZone::UTC)
            .expect("UTC has every midnight")
            .timestamp()
    };
    make("dates", name, label, move |v| {
        let from = v[0].parse::<Date>().ok().map(|d| column.ge(at(d)));
        let until = v[1].parse::<Date>().ok();
        let until = until.map(|d| column.lt(at(d + 1.day())));
        db::all([from, until])
    })
}

impl Filter {
    /// Lets users choose several values. A record needs one of them.
    pub fn multiple(mut self) -> Self {
        self.field = self.field.multiple();
        self
    }

    /// Puts a search box in a select.
    pub fn searchable(mut self) -> Self {
        self.field = self.field.searchable();
        self
    }

    /// Uses the browser's own select.
    pub fn native(mut self) -> Self {
        self.field = self.field.native();
        self
    }

    /// Text that is shown while nothing is chosen.
    pub fn placeholder(mut self, text: &'static str) -> Self {
        self.field = self.field.placeholder(text);
        self
    }

    /// Renames the options of a [`yes_no_filter`] or [`empty_filter`].
    pub fn labels(mut self, yes: &'static str, no: &'static str) -> Self {
        self.field = self
            .field
            .choices([Choice::new("yes", yes), Choice::new("no", no)])
            .clearable();
        self
    }

    /// Set when the table opens: a value, or a list of them with `multiple`. A toggle takes `on`.
    pub fn default_value(mut self, value: impl Into<Value>) -> Self {
        self.field = self.field.default_value(value);
        self
    }

    pub(crate) fn remote(&self) -> Option<&Remote> {
        self.field.choosing.remote.as_ref()
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        if self.field.key.is_empty() || self.field.label.is_empty() {
            return Err(format!(
                "larakit: filter {:?} needs a name and a label",
                self.field.key
            ));
        }
        self.field.choosing.check(self.field.key, self.field.kind)
    }

    /// The condition that a request asks for. Empty is no filter.
    pub(crate) fn read(
        &self,
        request: &Request,
        mut asked: Vec<String>,
    ) -> Result<Option<Condition>, InvalidInput> {
        let wrong =
            |text: &str| Err(InvalidInput::new().with(format!("filter.{}", self.field.key), text));
        if self.field.kind == "dates" {
            if asked.len() != 2 {
                return wrong(&crate::words::say(request, "server.twoDates"));
            }
            for v in asked.iter().filter(|v| !v.is_empty()) {
                let plain = v.len() == 10 && v.is_ascii();
                match v.parse::<Date>() {
                    Ok(d) if plain && (1..=9000).contains(&d.year()) => {}
                    _ => return wrong(&crate::words::say(request, "server.notDate")),
                }
            }
            if asked.iter().all(String::is_empty) {
                return Ok(None);
            }
            return Ok(Some((self.apply)(&asked)));
        }
        asked.retain(|v| !v.is_empty());
        if asked.is_empty() {
            return Ok(None);
        }
        if asked.len() > ASKED || (asked.len() > 1 && !self.field.choosing.multiple) {
            return wrong(&crate::words::say(request, "server.tooManyValues"));
        }
        if self.field.kind == "toggle" && asked[0] != "on" {
            return wrong(&crate::words::say(request, "server.onOrEmpty"));
        }
        if self.field.kind == "select"
            && self.remote().is_none()
            && !asked.iter().all(|v| self.field.choosing.offers(v))
        {
            return wrong(&crate::words::say(request, "server.notOption"));
        }
        Ok(Some((self.apply)(&asked)))
    }
}
