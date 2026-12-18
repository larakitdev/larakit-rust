//! Table columns made from a model's columns. See [`TextColumn`].

use std::any::Any;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use laravel::db::Decode;
use laravel::model::{Column as ModelColumn, Model};
use serde::Serialize;
use serde_json::Value;

use crate::resource::{Column, Plain, Search, Sort, Text, contains, text};

/// The mode of a column made from a model's column. It knows how to sort and search by it.
pub struct Typed {
    sort: Option<Sort>,
    search: Option<Search>,
}

/// A column that shows its value as text, or as a badge with [`Column::badge`]. Columns made
/// from a model's columns are named once:
///
/// ```no_run
/// # use laravel::model::model;
/// # use laravel::time::Timestamp;
/// # #[model] pub struct Post { pub id: i64, pub title: String, pub status: String, pub featured: bool, pub created_at: Timestamp }
/// use larakit::{IconColumn, Resource, TextColumn};
///
/// Resource::new("posts", "Posts", Post::query).columns([
///     TextColumn::make(Post::title).sortable().searchable(),
///     TextColumn::make(Post::status).badge().colors([("draft", "warning"), ("published", "success")]),
///     IconColumn::make(Post::featured),
///     TextColumn::make(Post::created_at).label("Created").date_time().sortable(),
///     TextColumn::computed("shout", |p: &Post| p.title.to_uppercase()),
/// ]);
/// ```
///
/// The key is the column's name and the label is made from it: `created_at` is shown as
/// "Created at", or as the panel's text `labels.created_at` in the visitor's language when there
/// is one, unless [`Column::label`] says otherwise. The compiler checks that the column
/// belongs to the resource's model:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub title: String }
/// # #[model] pub struct User { pub id: i64, pub name: String }
/// use larakit::{Resource, TextColumn};
///
/// Resource::new("posts", "Posts", Post::query).columns([TextColumn::make(User::name)]);
/// ```
///
/// and that an icon column shows a yes or no:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub title: String }
/// use larakit::{IconColumn, Resource};
///
/// Resource::new("posts", "Posts", Post::query).columns([IconColumn::make(Post::title)]);
/// ```
pub struct TextColumn;

/// A column that shows a yes or no as a check or a cross.
pub struct IconColumn;

/// A column that shows a picture. The column's value is its address.
pub struct ImageColumn;

/// A column that shows a CSS color it holds, such as `#bef264`.
pub struct ColorColumn;

/// The types of model column that hold a yes or no, for an [`IconColumn`] or a
/// [`Toggle`](crate::Toggle): `bool` and `Option<bool>`.
pub trait YesOrNo {}

impl YesOrNo for bool {}

impl YesOrNo for Option<bool> {}

impl TextColumn {
    /// Shows `column` as text.
    pub fn make<M, T>(column: ModelColumn<M, T>) -> Column<M, Typed>
    where
        M: Model + 'static,
        T: Serialize + Decode + Send + Sync + 'static,
    {
        of_kind("text", column)
    }

    /// Shows a value that no single column holds, such as one of a related row. It sorts and
    /// searches only with [`Column::sortable_by`] and [`Column::searchable_by`].
    pub fn computed<M, V: Into<Value>>(
        key: &'static str,
        read: impl Fn(&M) -> V + Send + Sync + 'static,
    ) -> Column<M, Typed> {
        Column {
            made: true,
            ..text(key, label_of(key), read).with_mode(Typed {
                sort: None,
                search: None,
            })
        }
    }
}

impl IconColumn {
    /// Shows `column` as a check or a cross.
    pub fn make<M, T>(column: ModelColumn<M, T>) -> Column<M, Typed>
    where
        M: Model + 'static,
        T: YesOrNo + Serialize + Decode + Send + Sync + 'static,
    {
        of_kind("boolean", column)
    }
}

impl ImageColumn {
    /// Shows the picture whose address `column` holds.
    pub fn make<M, T>(column: ModelColumn<M, T>) -> Column<M, Typed>
    where
        M: Model + 'static,
        T: Serialize + Decode + Send + Sync + 'static,
    {
        of_kind("image", column)
    }
}

impl ColorColumn {
    /// Shows the CSS color `column` holds.
    pub fn make<M, T>(column: ModelColumn<M, T>) -> Column<M, Typed>
    where
        M: Model + 'static,
        T: Serialize + Decode + Send + Sync + 'static,
    {
        of_kind("color", column)
    }
}

impl<M> Column<M, Typed> {
    /// Replaces the label made from the column's name.
    pub fn label(mut self, label: &'static str) -> Self {
        self.label = label;
        self.made = false;
        self
    }

    /// Shows a text column's value as a badge.
    pub fn badge(mut self) -> Self {
        match self.kind {
            "text" => self.kind = "badge",
            _ => self.problem = Some("only a text column is shown as a badge"),
        }
        self
    }

    /// Lets users sort by the column.
    pub fn sortable(mut self) -> Self {
        match &self.mode.sort {
            Some(sort) => self.sort = Some(sort.clone()),
            None => self.problem = Some("a computed column sorts with sortable_by"),
        }
        self
    }

    /// Includes the column in search. Only a column that holds text can be searched.
    pub fn searchable(mut self) -> Self {
        match (&self.mode.search, &self.mode.sort) {
            (Some(search), _) => self.search = Some(search.clone()),
            (None, Some(_)) => self.problem = Some("only a column that holds text can be searched"),
            (None, None) => self.problem = Some("a computed column searches with searchable_by"),
        }
        self
    }
}

impl<M> From<Column<M, Typed>> for Column<M> {
    fn from(column: Column<M, Typed>) -> Self {
        column.with_mode(Plain)
    }
}

/// A column of `kind` that reads, sorts by and searches `column`.
fn of_kind<M, T>(kind: &'static str, column: ModelColumn<M, T>) -> Column<M, Typed>
where
    M: Model + 'static,
    T: Serialize + Decode + Send + Sync + 'static,
{
    let sort: Sort = Arc::new(move |desc| if desc { column.desc() } else { column.asc() });
    Column {
        kind,
        made: true,
        ..text(column.name(), label_of(column.name()), json_of(column)).with_mode(Typed {
            sort: Some(sort),
            search: own_search(column),
        })
    }
}

/// Reads a model's column as JSON.
pub(crate) fn json_of<M: 'static, T: Serialize + 'static>(
    column: ModelColumn<M, T>,
) -> impl Fn(&M) -> Value + Send + Sync + 'static {
    move |m| serde_json::to_value(column.get(m)).unwrap_or(Value::Null)
}

/// Searches a column that holds text, a `String` or an `Option<String>`. Other columns can't be
/// searched.
fn own_search<M: Model + 'static, T: 'static>(column: ModelColumn<M, T>) -> Option<Search> {
    let any = &column as &dyn Any;
    if let Some(&text) = any.downcast_ref::<ModelColumn<M, String>>() {
        return Some(searching(text));
    }
    let nullable_text = *any.downcast_ref::<ModelColumn<M, Option<String>>>()?;
    Some(searching(nullable_text))
}

fn searching<M: Model + 'static, T: Text + 'static>(column: ModelColumn<M, T>) -> Search {
    Arc::new(move |text| contains(column, text))
}

/// The label made from a key: `created_at` is "Created at" and `user.name` "User name". The visitor's
/// language may have its own, `labels.<key>`. Each label is made once and kept, as
/// labels live as long as the panel.
pub(crate) fn label_of(name: &'static str) -> &'static str {
    static MADE: OnceLock<Mutex<HashMap<&'static str, &'static str>>> = OnceLock::new();
    let mut made = MADE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    made.entry(name).or_insert_with(|| {
        let words = name.replace(['_', '.'], " ");
        let mut chars = words.chars();
        let label: String = match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        };
        Box::leak(label.into_boxed_str())
    })
}
