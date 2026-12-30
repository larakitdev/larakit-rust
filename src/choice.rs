use std::future::Future;
use std::sync::Arc;

use laravel::db::Builder;
use laravel::http::Request;
use laravel::model::{Column as ModelColumn, Model};
use laravel::validation::ValidatesRequest;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::action::BoxFuture;
use crate::resource::{Field, contains, field};
use crate::rich::{clean_rich_input, rich_keys};

pub(crate) const SHOWN: usize = 50;
pub(crate) const ASKED: usize = 200;

/// One option of a select.
#[derive(Clone)]
pub struct Choice {
    pub(crate) value: Value,
    label: String,
    group: String,
    description: String,
    pub icon: &'static str,
    pub(crate) disabled: bool,
}

impl Choice {
    /// `value` is text, a whole number, true or false, and the form sends it as it is.
    pub fn new(value: impl Into<Value>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            group: String::new(),
            description: String::new(),
            icon: "",
            disabled: false,
        }
    }

    /// The heading above the option.
    pub fn group(mut self, group: impl Into<String>) -> Self {
        self.group = group.into();
        self
    }

    /// Small text below the label.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// An icon name shown beside the option.
    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = icon;
        self
    }

    /// Shows the option, but nobody can choose it.
    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }

    pub(crate) fn define(&self) -> Value {
        let mut v = json!({ "value": self.value, "label": self.label });
        if !self.group.is_empty() {
            v["group"] = json!(self.group);
        }
        if !self.description.is_empty() {
            v["description"] = json!(self.description);
        }
        if !self.icon.is_empty() {
            v["icon"] = json!(self.icon);
        }
        if self.disabled {
            v["disabled"] = json!(true);
        }
        v
    }
}

type Asked = BoxFuture<laravel::Result<Vec<Choice>>>;

#[derive(Clone)]
pub(crate) struct Remote {
    pub search: Arc<dyn Fn(String) -> Asked + Send + Sync>,
    pub find: Arc<dyn Fn(Vec<String>) -> Asked + Send + Sync>,
}

type Save = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<Choice>> + Send + Sync>;

/// The form that adds an option to a select.
#[derive(Clone)]
pub(crate) struct Creating {
    pub fields: Arc<Vec<Field<()>>>,
    pub save: Option<Save>,
    allow: Arc<dyn Fn(&Request) -> bool + Send + Sync>,
}

impl Default for Creating {
    fn default() -> Self {
        Self {
            fields: Arc::default(),
            save: None,
            allow: Arc::new(|_| true),
        }
    }
}

impl Creating {
    pub fn allowed(&self, request: &Request) -> bool {
        (self.allow)(request)
    }

    fn check(&self, key: &str) -> Result<(), String> {
        if self.save.is_none() || self.fields.is_empty() {
            return Err(format!(
                "larakit: field {key}: a new option needs creating with fields"
            ));
        }
        for (i, f) in self.fields.iter().enumerate() {
            if f.choosing.remote.is_some() || f.choosing.creating.is_some() {
                return Err(format!(
                    "larakit: field {key}: {} of a new option can't get its own choices from the server",
                    f.key
                ));
            }
            if f.key.is_empty() || self.fields[..i].iter().any(|b| b.key == f.key) {
                return Err(format!(
                    "larakit: field {key}: the fields of a new option need a key of their own"
                ));
            }
            f.check()?;
            if !f.form.plain() {
                return Err(format!(
                    "larakit: field {key}: {} of a new option is always shown",
                    f.key
                ));
            }
        }
        Ok(())
    }
}

/// How a select works.
#[derive(Clone, Default)]
pub(crate) struct Choosing {
    pub options: Vec<Choice>,
    pub remote: Option<Remote>,
    pub creating: Option<Creating>,
    pub multiple: bool,
    /// Chooses records of a relationship, which save with the record.
    pub linked: bool,
    searchable: bool,
    native: bool,
    clearable: bool,
    pub max_items: usize,
    pub placeholder: &'static str,
    /// Takes values that are not among the choices.
    pub any_value: bool,
}

impl Choosing {
    /// `new` is the form for a new option, when this visitor may add one.
    pub fn define(&self, new: Option<Vec<Value>>) -> Option<Value> {
        let mut v = serde_json::Map::new();
        for (key, on) in [
            ("multiple", self.multiple),
            ("searchable", self.searchable),
            ("native", self.native),
            ("clearable", self.clearable),
            ("remote", self.remote.is_some()),
        ] {
            if on {
                v.insert(key.into(), json!(true));
            }
        }
        if self.max_items > 0 {
            v.insert("maxItems".into(), json!(self.max_items));
        }
        if !self.placeholder.is_empty() {
            v.insert("placeholder".into(), json!(self.placeholder));
        }
        if let Some(fields) = new {
            v.insert("create".into(), json!({ "fields": fields }));
        }
        (!v.is_empty()).then_some(Value::Object(v))
    }

    /// Whether `value` can be chosen from the fixed list.
    pub fn offers(&self, value: &str) -> bool {
        let same = |v: &Value| {
            v.as_str()
                .map_or_else(|| *v == json!(value.parse::<i64>().ok()), |t| t == value)
        };
        self.options.iter().any(|o| !o.disabled && same(&o.value))
    }

    pub fn check(&self, key: &str, kind: &str) -> Result<(), String> {
        let fail = |problem: String| Err(format!("larakit: field {key}: {problem}"));
        // A file field may take several files, and a number of them, but has no options.
        let files = kind == "file" && self.remote.is_none() && !self.searchable;
        if files && self.creating.is_none() && self.options.is_empty() {
            return Ok(());
        }
        if !["select", "radio", "checkboxes", "buttons"].contains(&kind) {
            if self.any_value
                || self.define(None).is_some()
                || self.creating.is_some()
                || !self.options.is_empty()
            {
                return fail("it is not a select, so it has no choices".into());
            }
            return Ok(());
        }
        if kind != "select" && (self.native || self.clearable || self.creating.is_some()) {
            return fail("only a select can be native or clearable, or add options".into());
        }
        if ["radio", "buttons"].contains(&kind) && (self.remote.is_some() || self.searchable) {
            return fail("it has its own list, without search".into());
        }
        if (kind == "checkboxes" && !self.multiple) || (kind == "radio" && self.multiple) {
            return fail("a radio has one value, a checkbox list several".into());
        }
        if self.native && (self.multiple || self.searchable) {
            return fail("the browser's own select can't search or choose several".into());
        }
        if self.max_items > 0 && !self.multiple {
            return fail("max_items needs multiple".into());
        }
        if self.remote.is_some() && !self.options.is_empty() {
            return fail("it gets its choices from the server, so it has no list".into());
        }
        if let Some(new) = &self.creating {
            if self.remote.is_none() {
                return fail("only a select that asks the server can add options".into());
            }
            new.check(key)?;
        }
        let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
        for (i, o) in self.options.iter().enumerate() {
            if !(o.value.is_string()
                || o.value.is_boolean()
                || o.value.is_i64()
                || o.value.is_u64())
            {
                return fail("a choice must be text, a whole number, true or false".into());
            }
            let value = text(&o.value);
            let twice = self.options[..i].iter().any(|b| text(&b.value) == value);
            if value.is_empty() || o.label.is_empty() || twice {
                return fail(format!(
                    "choice {value:?} needs a label and a value of its own"
                ));
            }
        }
        Ok(())
    }
}

/// Lets users choose one of a few texts. For labels, groups and more, use [`Field::choices`].
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`Select`](crate::Select).
pub fn select<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    options: &[&str],
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("select", key, label, read).choices(options.iter().map(|o| Choice::new(*o, *o)))
}

/// Asks the server while the user types. `search` finds choices for a text, which is empty at
/// first, and `find` the choices with these values. Both decide what this user may see.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`SelectSearch`](crate::SelectSearch).
pub fn select_search<M, V, S, SF, F, FF>(
    key: &'static str,
    label: &'static str,
    search: S,
    find: F,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M>
where
    V: Into<Value>,
    S: Fn(String) -> SF + Send + Sync + 'static,
    SF: Future<Output = laravel::Result<Vec<Choice>>> + Send + 'static,
    F: Fn(Vec<String>) -> FF + Send + Sync + 'static,
    FF: Future<Output = laravel::Result<Vec<Choice>>> + Send + 'static,
{
    let mut made = field("select", key, label, read).searchable();
    made.choosing.remote = Some(Remote {
        search: Arc::new(move |text| Box::pin(search(text))),
        find: Arc::new(move |values| Box::pin(find(values))),
    });
    made
}

/// Chooses a record of another model, such as the author of a post, and searches its column as
/// the user types: `SelectFrom::make(Post::user_id, User::query, User::name)`.
/// `query` limits the records: the server accepts only one of them, or the one that is saved already.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`SelectFrom`](crate::SelectFrom).
pub fn select_from<M, R: Model, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    query: impl Fn() -> Builder<R> + Send + Sync + 'static,
    column: ModelColumn<R, String>,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    let query = Arc::new(query);
    let list = move |items: Vec<R>| -> Vec<Choice> {
        items
            .iter()
            .map(|r| {
                let key = R::META.key.get(r);
                let value = serde_json::to_value(key).unwrap_or_else(|_| json!(key.to_string()));
                Choice::new(value, column.get(r).clone())
            })
            .collect()
    };
    let start = query.clone();
    select_search(
        key,
        label,
        move |text| {
            let mut q = start();
            if !text.is_empty() {
                q = q.filter(contains(column, &text));
            }
            let q = q
                .order_by(column.asc())
                .order_by(R::META.key.asc())
                .limit(SHOWN as u64 + 1);
            async move { Ok(list(q.get().await?)) }
        },
        move |values| {
            let keys: Vec<R::Key> = values
                .iter()
                // A value that can't be a key belongs to no record.
                .filter_map(|v| crate::parse_key(v))
                .collect();
            let q = query();
            async move { Ok(list(q.find_many(keys).await?)) }
        },
        read,
    )
}

/// Chooses records of a `#[belongs_to_many]` relationship, such as the tags of a post. `read`
/// gives the keys of the linked records, so the resource's query must load them:
/// `Post::query().with(Post::tags)` and
/// `SelectMany::computed("tags", Tag::query, Tag::name, |p: &Post| p.tags.iter().map(|t| t.id).collect())`.
///
/// The form's `create` and `update` link the records, with `post.tags().sync(input.tags)`. Both run
/// in a transaction. The server accepts only records of `query`, and those that are linked already.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`SelectMany`](crate::SelectMany).
pub fn select_many<M, R: Model, K: Into<Value> + Ord>(
    key: &'static str,
    label: &'static str,
    query: impl Fn() -> Builder<R> + Send + Sync + 'static,
    column: ModelColumn<R, String>,
    read: impl Fn(&M) -> Vec<K> + Send + Sync + 'static,
) -> Field<M> {
    select_from(key, label, query, column, move |m| {
        let mut keys = read(m);
        // In order, so that the version does not depend on how the database sorts.
        keys.sort();
        keys.into_iter().map(Into::into).collect::<Vec<Value>>()
    })
    .multiple()
    .linked()
}

/// Reads nothing, for a field made with a function in a form without a model. Fields made with
/// `keyed`, such as [`TextInput::keyed`](crate::TextInput::keyed), don't need it.
///
/// Deprecated from 0.6.0 and gone in 0.7.0, with the functions that take it.
pub fn nothing<M>(_: &M) -> Value {
    Value::Null
}

impl<M> Field<M> {
    /// Lets users add an option that is not there yet, without leaving the form. `In` is
    /// validated, then `save` stores it and gives back the new option:
    /// `.creating([TextInput::keyed("name")], |input: TagInput| async move { .. })`.
    pub fn creating<In, S, F>(
        mut self,
        fields: impl IntoIterator<Item = Field<()>>,
        save: S,
    ) -> Self
    where
        In: DeserializeOwned + ValidatesRequest + Send + 'static,
        S: Fn(In) -> F + Send + Sync + 'static,
        F: Future<Output = laravel::Result<Choice>> + Send + 'static,
    {
        let save = Arc::new(save);
        let new = self.choosing.creating.get_or_insert_default();
        new.fields = Arc::new(fields.into_iter().collect());
        let rich = rich_keys(&new.fields);
        let named = crate::labels::labels(&new.fields);
        new.save = Some(Arc::new(move |mut request| {
            let (save, named) = (save.clone(), named.clone());
            clean_rich_input(&mut request, &rich);
            Box::pin(async move {
                let input = crate::labels::validated::<In>(&request, &named).await?;
                save(input).await
            })
        }));
        self
    }

    /// Decides who may add an option. Only someone who may fill in the field, on the create or the edit form, can
    /// ever add one; the default lets all of them.
    pub fn allow_creating(
        mut self,
        check: impl Fn(&Request) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.choosing.creating.get_or_insert_default().allow = Arc::new(check);
        self
    }

    /// Sets the options of a select, in order.
    pub fn choices(mut self, choices: impl IntoIterator<Item = Choice>) -> Self {
        self.choosing.options = choices.into_iter().collect();
        self
    }

    /// Lets a select, radio, toggle buttons or checkbox list save a value that is not one of its
    /// choices, which the server refuses otherwise. The form's input must then check the value,
    /// since anyone can send any text.
    pub fn any_value(mut self) -> Self {
        self.choosing.any_value = true;
        self
    }

    /// Puts a search box in a select.
    pub fn searchable(mut self) -> Self {
        self.choosing.searchable = true;
        self
    }

    pub(crate) fn linked(mut self) -> Self {
        self.choosing.linked = true;
        self
    }

    /// Lets users choose several options. The value is a list.
    pub fn multiple(mut self) -> Self {
        self.choosing.multiple = true;
        self
    }

    /// Limits how many options users can choose, or how many items a tags or repeater field allows.
    /// The form's input must still check it.
    pub fn max_items(mut self, n: usize) -> Self {
        if matches!(self.kind, "tags" | "repeater") {
            return self.look("maxItems", n);
        }
        self.choosing.max_items = n;
        self
    }

    /// Lets users choose nothing again.
    pub fn clearable(mut self) -> Self {
        self.choosing.clearable = true;
        self
    }

    /// Uses the browser's own select, which suits a short list on a phone.
    pub fn native(mut self) -> Self {
        self.choosing.native = true;
        self
    }

    /// What a new record starts with: a list with `multiple`, true or false for a checkbox.
    pub fn default_value(mut self, value: impl Into<Value>) -> Self {
        self.start = Some(value.into());
        self
    }
}
