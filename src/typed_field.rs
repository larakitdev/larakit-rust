//! Form fields made from a model's columns or from a key. See [`TextInput`].

use std::future::Future;

use laravel::db::Builder;
use laravel::model::{Column as ModelColumn, Model};
use laravel::time::{Timestamp, civil};
use serde::Serialize;
use serde_json::Value;

use crate::choice::{Choice, nothing, select_from, select_many, select_search};
use crate::form::{hidden_field, repeater};
use crate::resource::{Field, field};
use crate::rolesfield::roles_field;
use crate::typed_column::{YesOrNo, json_of, label_of};

/// Edits a line of text, or a number, an email address, a color and more with the methods of
/// [`Field`]. Every field has a type such as this one, which names the field once:
///
/// - `make` takes a column of the model. The key is the column's name and the form shows its value.
/// - `keyed` takes a key, for a form without a model: a page's, an action's, a repeater's rows or
///   the form of a new option.
/// - `computed` takes a key and a closure, for a value no single column holds.
///
/// ```no_run
/// # use laravel::db::Json;
/// # use laravel::hash::PasswordHash;
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64, pub name: String, #[serde(skip)] pub password: PasswordHash }
/// # #[model] pub struct Post { pub id: i64, pub title: String, pub sku: String, pub status: String, pub featured: bool, pub user_id: i64, pub lines: Json<Vec<String>> }
/// use larakit::{Choice, Field, Item, Repeater, Select, SelectFrom, TextInput, Toggle, items};
///
/// let form: Vec<Item<Post>> = items![
///     TextInput::make(Post::title).required(),
///     TextInput::make(Post::sku).label("SKU"),
///     Select::make(Post::status).choices([Choice::new("draft", "Draft"), Choice::new("live", "Live")]),
///     Toggle::make(Post::featured),
///     SelectFrom::make(Post::user_id, User::query, User::name),
///     TextInput::computed("shout", |p: &Post| p.title.to_uppercase()).disabled(),
///     Repeater::make(Post::lines, [TextInput::keyed("sku")]),
/// ];
/// let reason: Field<()> = TextInput::keyed("reason");
/// let password: Field<User> = TextInput::password(User::password);
/// ```
///
/// The label is made from the key: `published_at` is shown as "Published at", or as the panel's
/// text `labels.published_at` in the visitor's language when there is one, unless
/// [`Field::label`] says otherwise. The compiler checks that a column belongs to the form's model:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub title: String }
/// # #[model] pub struct User { pub id: i64, pub name: String }
/// use larakit::{Item, TextInput, items};
///
/// let form: Vec<Item<Post>> = items![TextInput::make(User::name)];
/// ```
///
/// that a field of a model's form is not made from a key alone:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub title: String }
/// use larakit::{Item, TextInput, items};
///
/// let form: Vec<Item<Post>> = items![TextInput::keyed("title")];
/// ```
///
/// and that a toggle or a checkbox edits a yes or no:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub title: String }
/// use larakit::{Item, Toggle, items};
///
/// let form: Vec<Item<Post>> = items![Toggle::make(Post::title)];
/// ```
pub struct TextInput;

impl TextInput {
    /// Edits a password, such as `TextInput::password(User::password)`. The column gives only the
    /// key and the label: its value is never read, and the form starts empty, so an empty password
    /// should mean "unchanged".
    pub fn password<M: 'static, T: 'static>(column: ModelColumn<M, T>) -> Field<M> {
        build("text", column.name(), nothing).password()
    }
}

/// The constructors of fields that take nothing but a column, a key or a closure.
macro_rules! constructors {
    ($($name:ident $kind:literal;)*) => { $(
        impl $name {
            /// Edits `column`.
            pub fn make<M: 'static, T: Serialize + 'static>(column: ModelColumn<M, T>) -> Field<M> {
                of_column($kind, column)
            }

            /// Edits the value `key` of a form without a model.
            pub fn keyed(key: &'static str) -> Field<()> {
                of_key($kind, key)
            }

            /// Edits a value that no single column holds.
            pub fn computed<M, V: Into<Value>>(
                key: &'static str,
                read: impl Fn(&M) -> V + Send + Sync + 'static,
            ) -> Field<M> {
                build($kind, key, read)
            }
        }
    )* };
}

/// As `constructors`, for fields that edit a yes or no.
macro_rules! switches {
    ($($name:ident $kind:literal;)*) => { $(
        impl $name {
            /// Edits `column`, a `bool` or an `Option<bool>`, where `None` is off.
            pub fn make<M: 'static, T: YesOrNo + Serialize + 'static>(
                column: ModelColumn<M, T>,
            ) -> Field<M> {
                of_column($kind, column)
            }

            /// Edits the value `key` of a form without a model.
            pub fn keyed(key: &'static str) -> Field<()> {
                of_key($kind, key)
            }

            /// Edits a yes or no that no single column holds.
            pub fn computed<M>(
                key: &'static str,
                read: impl Fn(&M) -> bool + Send + Sync + 'static,
            ) -> Field<M> {
                build($kind, key, read)
            }
        }
    )* };
}

/// Edits several lines of text.
pub struct Textarea;

/// Edits formatted text, and sends sanitized HTML.
pub struct RichEditor;

/// Edits Markdown prose.
pub struct MarkdownEditor;

/// Edits source code, with an optional [`language`](Field::language).
pub struct CodeEditor;

/// Lets users choose one of the options that [`Field::choices`] gives, or several with
/// [`Field::multiple`].
pub struct Select;

/// Lets users choose one of a few options, given with [`Field::choices`], that are all in sight.
pub struct Radio;

/// Lets users choose one of a few options, given with [`Field::choices`], that look like buttons.
pub struct ToggleButtons;

/// Lets users choose several of the options that [`Field::choices`] gives. The value is a list.
/// For the records of a relationship, use [`SelectMany`] with [`Field::as_checkboxes`].
pub struct CheckboxList;

/// Edits a list of short texts.
pub struct TagsInput;

/// Edits a map of string keys to string values.
pub struct KeyValue;

/// Edits a number or range along a track.
pub struct Slider;

/// Edits a multi-digit verification code.
pub struct OneTimeCode;

/// Edits a day, sent as `2026-01-31`. Of a column that holds a moment it edits the day in UTC.
/// A [`computed`](Self::computed) one is read in the same form.
pub struct DatePicker;

/// Edits a moment, sent as `2026-01-31T12:00:00Z`, and shown in the visitor's time zone.
/// A [`computed`](Self::computed) one is read in the same form.
pub struct DateTimePicker;

/// Edits a time of day, sent as `12:00` or `12:00:30`. Of a column that holds a moment it edits
/// the time in UTC. A [`computed`](Self::computed) one is read in the same form.
pub struct TimePicker;

/// Uploads a file to a storage disk. The model keeps its path, or a list of paths with
/// [`Field::multiple`]. Files are stored under random names in the screen's name, or in
/// [`Field::directory`], on the default disk or [`Field::disk`].
pub struct FileUpload;

constructors! {
    TextInput "text";
    Textarea "textarea";
    RichEditor "rich";
    MarkdownEditor "markdown";
    CodeEditor "code";
    Select "select";
    Radio "radio";
    ToggleButtons "buttons";
    CheckboxList "checkboxes";
    TagsInput "tags";
    KeyValue "keyvalue";
    Slider "slider";
    OneTimeCode "otp";
    DatePicker "date";
    DateTimePicker "datetime";
    TimePicker "time";
    FileUpload "file";
}

/// Edits a true or false value with a checkbox.
pub struct Checkbox;

/// Edits a true or false value with a switch.
pub struct Toggle;

switches! {
    Checkbox "checkbox";
    Toggle "toggle";
}

/// Sends a value that nobody sees. A visitor can still change it, so the form's input must check it.
pub struct HiddenField;

impl HiddenField {
    /// Sends the value of `column`.
    pub fn make<M: 'static, T: Serialize + 'static>(column: ModelColumn<M, T>) -> Field<M> {
        hidden_field(column.name(), json_of(column))
    }

    /// Sends the value `key` of a form without a model.
    pub fn keyed(key: &'static str) -> Field<()> {
        hidden_field(key, nothing)
    }

    /// Sends a value that no single column holds.
    pub fn computed<M, V: Into<Value>>(
        key: &'static str,
        read: impl Fn(&M) -> V + Send + Sync + 'static,
    ) -> Field<M> {
        hidden_field(key, read)
    }
}

/// Edits a value with a plugin's component. `kind` is `plugin/name`.
pub struct CustomField;

impl CustomField {
    /// Edits `column`.
    pub fn make<M: 'static, T: Serialize + 'static>(
        kind: &'static str,
        column: ModelColumn<M, T>,
    ) -> Field<M> {
        of_column(kind, column)
    }

    /// Edits the value `key` of a form without a model.
    pub fn keyed(kind: &'static str, key: &'static str) -> Field<()> {
        of_key(kind, key)
    }

    /// Edits a value that no single column holds.
    pub fn computed<M, V: Into<Value>>(
        kind: &'static str,
        key: &'static str,
        read: impl Fn(&M) -> V + Send + Sync + 'static,
    ) -> Field<M> {
        build(kind, key, read)
    }
}

/// Edits a list of structured items, each with its own `fields`, which are named with `keyed`:
/// `Repeater::make(Order::items, [TextInput::keyed("sku")])`.
pub struct Repeater;

impl Repeater {
    /// Edits the list that `column` holds.
    pub fn make<M: 'static, T: Serialize + 'static>(
        column: ModelColumn<M, T>,
        fields: impl IntoIterator<Item = Field<()>>,
    ) -> Field<M> {
        Self::computed(column.name(), fields, json_of(column))
    }

    /// Edits the list `key` of a form without a model.
    pub fn keyed(key: &'static str, fields: impl IntoIterator<Item = Field<()>>) -> Field<()> {
        Self::computed(key, fields, nothing)
    }

    /// Edits a list that no single column holds.
    pub fn computed<M, V: Into<Value>>(
        key: &'static str,
        fields: impl IntoIterator<Item = Field<()>>,
        read: impl Fn(&M) -> V + Send + Sync + 'static,
    ) -> Field<M> {
        made(repeater(key, label_of(key), fields, read))
    }
}

/// Chooses a record of another model, such as the author of a post, and searches its `name` as
/// the user types: `SelectFrom::make(Post::user_id, User::query, User::name)`. `query` limits the
/// records. The form's input must still check the value.
pub struct SelectFrom;

impl SelectFrom {
    /// Edits the choice `key` of a repeater's rows in a resource's form. A form without a model,
    /// such as an action's or a page's, refuses it at start-up.
    pub fn keyed<R: Model>(
        key: &'static str,
        query: impl Fn() -> Builder<R> + Send + Sync + 'static,
        name: ModelColumn<R, String>,
    ) -> Field<()> {
        Self::computed(key, query, name, nothing)
    }

    /// Edits `column`, which holds the key of the chosen record.
    pub fn make<M: 'static, T: Serialize + 'static, R: Model>(
        column: ModelColumn<M, T>,
        query: impl Fn() -> Builder<R> + Send + Sync + 'static,
        name: ModelColumn<R, String>,
    ) -> Field<M> {
        Self::computed(column.name(), query, name, json_of(column))
    }

    /// Edits a value that no single column holds.
    pub fn computed<M, R: Model, V: Into<Value>>(
        key: &'static str,
        query: impl Fn() -> Builder<R> + Send + Sync + 'static,
        name: ModelColumn<R, String>,
        read: impl Fn(&M) -> V + Send + Sync + 'static,
    ) -> Field<M> {
        made(select_from(key, label_of(key), query, name, read))
    }
}

/// Chooses records of a `#[belongs_to_many]` relationship, such as the tags of a post. A
/// relationship is not a column, so it has only [`computed`](Self::computed).
pub struct SelectMany;

impl SelectMany {
    /// `read` gives the keys of the linked records, so the resource's query must load them:
    /// `Post::query().with(Post::tags)` and
    /// `SelectMany::computed("tags", Tag::query, Tag::name, |p: &Post| p.tags.iter().map(|t| t.id).collect())`.
    ///
    /// The form's `create` and `update` link the records, with `post.tags().sync(input.tags)`. Both
    /// run in a transaction. The form's input must still check the keys.
    pub fn computed<M, R: Model, K: Into<Value> + Ord>(
        key: &'static str,
        query: impl Fn() -> Builder<R> + Send + Sync + 'static,
        name: ModelColumn<R, String>,
        read: impl Fn(&M) -> Vec<K> + Send + Sync + 'static,
    ) -> Field<M> {
        made(select_many(key, label_of(key), query, name, read))
    }
}

/// Asks the server while the user types. `search` finds choices for a text, which is empty at
/// first, and `find` the choices with these values. Both decide what this user may see.
pub struct SelectSearch;

impl SelectSearch {
    /// Edits the choice `key` of a repeater's rows in a resource's form. A form without a model,
    /// such as an action's or a page's, refuses it at start-up.
    pub fn keyed<S, SF, F, FF>(key: &'static str, search: S, find: F) -> Field<()>
    where
        S: Fn(String) -> SF + Send + Sync + 'static,
        SF: Future<Output = laravel::Result<Vec<Choice>>> + Send + 'static,
        F: Fn(Vec<String>) -> FF + Send + Sync + 'static,
        FF: Future<Output = laravel::Result<Vec<Choice>>> + Send + 'static,
    {
        Self::computed(key, search, find, nothing)
    }

    /// Edits `column`, which holds the chosen value.
    pub fn make<M, T, S, SF, F, FF>(column: ModelColumn<M, T>, search: S, find: F) -> Field<M>
    where
        M: 'static,
        T: Serialize + 'static,
        S: Fn(String) -> SF + Send + Sync + 'static,
        SF: Future<Output = laravel::Result<Vec<Choice>>> + Send + 'static,
        F: Fn(Vec<String>) -> FF + Send + Sync + 'static,
        FF: Future<Output = laravel::Result<Vec<Choice>>> + Send + 'static,
    {
        Self::computed(column.name(), search, find, json_of(column))
    }

    /// Edits a value that no single column holds.
    pub fn computed<M, V, S, SF, F, FF>(
        key: &'static str,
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
        made(select_search(key, label_of(key), search, find, read))
    }
}

/// Gives a person roles in their own form, such as on a users screen. It lists the roles of the
/// database as checkboxes and saves them for the record's key, the same id that the roles' user
/// gives. It needs roles and the [roles screen](crate::Panel::roles_screen), and follows its
/// rules: only someone who may update roles sees it, a role with a permission the visitor lacks
/// can't be ticked or unticked, and nobody can change their own roles.
///
/// The form's input needs no field for it, and `create` and `update` leave it alone.
pub struct RolesField;

impl RolesField {
    /// The field, whose key is `roles`.
    pub fn make<M>() -> Field<M> {
        made(roles_field(label_of("roles")))
    }
}

/// A field of `kind` that edits `column`.
fn of_column<M: 'static, T: Serialize + 'static>(
    kind: &'static str,
    column: ModelColumn<M, T>,
) -> Field<M> {
    let read = json_of(column);
    build(kind, column.name(), move |m: &M| edited(kind, read(m)))
}

/// A field of `kind` in a form without a model, which reads nothing.
fn of_key(kind: &'static str, key: &'static str) -> Field<()> {
    build(kind, key, move |_: &()| edited(kind, Value::Null))
}

/// A field of `kind` with a label made from its key.
fn build<M, V: Into<Value>>(
    kind: &'static str,
    key: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    let field = made(field(kind, key, label_of(key), read));
    match kind {
        "checkboxes" => field.multiple(),
        "file" => field.with_files(),
        _ => field,
    }
}

/// Says that the field's label was made from its key.
fn made<M>(mut field: Field<M>) -> Field<M> {
    field.made = true;
    field
}

/// A column's value as a field of `kind` edits it: a switch is on or off, and a picker gets its
/// own part of a date and time, in UTC.
fn edited(kind: &str, value: Value) -> Value {
    match (kind, value) {
        ("checkbox" | "toggle", Value::Null) => false.into(),
        ("date", Value::String(text)) => part(text, "%Y-%m-%d").into(),
        ("time", Value::String(text)) => part(text, "%H:%M:%S").into(),
        (_, value) => value,
    }
}

/// The part of a date and time that `format` names. A text that isn't one stays as it is.
fn part(text: String, format: &str) -> String {
    if let Ok(moment) = text.parse::<Timestamp>() {
        return moment.strftime(format).to_string();
    }
    // A day or a time of day alone has no T between the two.
    match text.parse::<civil::DateTime>() {
        Ok(local) if text.contains('T') => local.strftime(format).to_string(),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use laravel::db::Json;
    use laravel::hash::PasswordHash;
    use laravel::http::Request;
    use laravel::model::model;
    use laravel::time::{Timestamp, civil};
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        Choice, Field, custom_field, date_picker, date_time_picker, file_upload, hidden_field,
        repeater, roles_field, select, select_many, text_input,
    };

    #[model]
    pub struct Post {
        pub id: i64,
        pub title: String,
        pub published_at: Option<Timestamp>,
        pub starts_on: civil::Date,
        pub local: civil::DateTime,
        pub featured: Option<bool>,
        #[serde(skip)]
        pub secret: PasswordHash,
        pub token: String,
        pub items: Json<Vec<i64>>,
        pub user_id: i64,
    }

    #[model]
    pub struct User {
        pub id: i64,
        pub name: String,
    }

    fn post() -> Post {
        Post {
            id: 1,
            title: "a".into(),
            published_at: Some("2026-01-31T23:30:15Z".parse().unwrap()),
            starts_on: civil::date(2026, 1, 31),
            local: civil::date(2026, 1, 31).at(9, 5, 0, 0),
            featured: None,
            secret: PasswordHash::from("hashed"),
            token: "kept".into(),
            items: Json(vec![1, 2]),
            user_id: 7,
            __connection: Default::default(),
        }
    }

    fn request() -> Request {
        Request::from_http(laravel::axum::http::Request::new(
            laravel::axum::body::Body::empty(),
        ))
    }

    async fn found(_: Vec<String>) -> laravel::Result<Vec<Choice>> {
        Ok(Vec::new())
    }

    async fn searched(_: String) -> laravel::Result<Vec<Choice>> {
        Ok(Vec::new())
    }

    /// The kind, key and label of a field whose label was made from its key.
    #[track_caller]
    fn named<M>(field: &Field<M>, kind: &str, key: &str, label: &str) {
        assert!(field.made, "{kind} {key}: the label is made");
        assert_eq!((field.kind, field.key, field.label), (kind, key, label));
    }

    /// The three constructors of the types that take nothing but a column, a key or a closure.
    macro_rules! named_once {
        ($($type:ident $kind:literal),* $(,)?) => { $(
            named(&$type::make(Post::published_at), $kind, "published_at", "Published at");
            named(&$type::keyed("published_at"), $kind, "published_at", "Published at");
            named(&$type::computed("user.name", |p: &Post| p.title.clone()), $kind, "user.name", "User name");
        )* };
    }

    #[test]
    fn plain_fields_are_named_once() {
        named_once!(
            TextInput "text", Textarea "textarea", RichEditor "rich", MarkdownEditor "markdown",
            CodeEditor "code", Select "select", Radio "radio", ToggleButtons "buttons",
            CheckboxList "checkboxes", TagsInput "tags", KeyValue "keyvalue", Slider "slider",
            OneTimeCode "otp", DatePicker "date", DateTimePicker "datetime", TimePicker "time",
            FileUpload "file",
        );
    }

    #[test]
    fn switches_are_named_once() {
        named(
            &Toggle::make(Post::featured),
            "toggle",
            "featured",
            "Featured",
        );
        named(&Toggle::keyed("is_open"), "toggle", "is_open", "Is open");
        named(
            &Toggle::computed("new", |p: &Post| p.id > 1),
            "toggle",
            "new",
            "New",
        );
        named(
            &Checkbox::make(Post::featured),
            "checkbox",
            "featured",
            "Featured",
        );
        named(
            &Checkbox::keyed("is_open"),
            "checkbox",
            "is_open",
            "Is open",
        );
        named(
            &Checkbox::computed("new", |p: &Post| p.id > 1),
            "checkbox",
            "new",
            "New",
        );
    }

    #[test]
    fn fields_with_more_arguments_are_named_once() {
        let stars = "stars/stars";
        named(
            &CustomField::make(stars, Post::title),
            stars,
            "title",
            "Title",
        );
        named(
            &CustomField::keyed(stars, "rating"),
            stars,
            "rating",
            "Rating",
        );
        named(
            &CustomField::computed(stars, "rating", |p: &Post| p.id),
            stars,
            "rating",
            "Rating",
        );

        let sku = || [TextInput::keyed("sku")];
        named(
            &Repeater::make(Post::items, sku()),
            "repeater",
            "items",
            "Items",
        );
        named(
            &Repeater::keyed("items", sku()),
            "repeater",
            "items",
            "Items",
        );
        named(
            &Repeater::computed("items", sku(), |p: &Post| p.items.0.clone()),
            "repeater",
            "items",
            "Items",
        );

        named(
            &SelectFrom::make(Post::user_id, User::query, User::name),
            "select",
            "user_id",
            "User id",
        );
        named(
            &SelectFrom::computed("user_id", User::query, User::name, |p: &Post| p.user_id),
            "select",
            "user_id",
            "User id",
        );

        named(
            &SelectSearch::make(Post::title, searched, found),
            "select",
            "title",
            "Title",
        );
        named(
            &SelectSearch::computed("city", searched, found, |p: &Post| p.title.clone()),
            "select",
            "city",
            "City",
        );

        named(
            &SelectMany::computed("tags", User::query, User::name, |_: &Post| vec![2, 1]),
            "select",
            "tags",
            "Tags",
        );
        let roles = RolesField::make::<Post>();
        named(&roles, "checkboxes", "roles", "Roles");
        assert!(roles.roles);
    }

    #[test]
    fn a_hidden_field_has_no_made_label() {
        for field in [
            HiddenField::make(Post::title),
            HiddenField::computed("title", |p: &Post| p.title.clone()),
        ] {
            assert!(!field.made);
            assert_eq!(
                field.define(&request()),
                hidden_field("title", |p: &Post| p.title.clone()).define(&request())
            );
            assert_eq!(field.value(&post()), "a");
        }
        assert_eq!(HiddenField::keyed("token").label, "token");
    }

    #[test]
    fn the_old_and_the_new_form_give_the_same_json() {
        #[track_caller]
        fn same(old: Field<Post>, new: Field<Post>) {
            assert_eq!(old.define(&request()), new.define(&request()));
            assert_eq!(old.value(&post()), new.value(&post()));
        }
        let title = |p: &Post| p.title.clone();
        same(
            text_input("title", "Headline", title),
            TextInput::make(Post::title).label("Headline"),
        );
        same(
            select("title", "Title", &["a", "b"], title),
            Select::make(Post::title).choices([Choice::new("a", "a"), Choice::new("b", "b")]),
        );
        same(
            date_time_picker("published_at", "Published at", |p: &Post| {
                p.published_at.map(|t| t.to_string())
            }),
            DateTimePicker::make(Post::published_at),
        );
        same(
            date_picker("starts_on", "Starts on", |p: &Post| p.starts_on.to_string()),
            DatePicker::make(Post::starts_on),
        );
        same(
            file_upload("title", "Title", title),
            FileUpload::make(Post::title),
        );
        same(
            custom_field("stars/stars", "title", "Title", title),
            CustomField::make("stars/stars", Post::title),
        );
        same(
            repeater(
                "items",
                "Items",
                [text_input("sku", "Sku", crate::nothing)],
                |p: &Post| p.items.0.clone(),
            ),
            Repeater::make(Post::items, [TextInput::keyed("sku")]),
        );
        same(
            select_many("tags", "Tags", User::query, User::name, |_: &Post| {
                vec![2, 1]
            }),
            SelectMany::computed("tags", User::query, User::name, |_: &Post| vec![2, 1]),
        );
        same(roles_field("Roles"), RolesField::make());
    }

    #[test]
    fn pickers_edit_a_moment_in_utc() {
        assert_eq!(
            DatePicker::make(Post::published_at).value(&post()),
            "2026-01-31"
        );
        assert_eq!(
            TimePicker::make(Post::published_at).value(&post()),
            "23:30:15"
        );
        assert_eq!(
            DateTimePicker::make(Post::published_at).value(&post()),
            "2026-01-31T23:30:15Z"
        );
    }

    #[test]
    fn pickers_take_their_part_of_a_date_and_time_without_a_zone() {
        assert_eq!(DatePicker::make(Post::local).value(&post()), "2026-01-31");
        assert_eq!(TimePicker::make(Post::local).value(&post()), "09:05:00");
    }

    #[test]
    fn a_picker_without_a_value_is_empty() {
        let unpublished = Post {
            published_at: None,
            ..post()
        };
        assert_eq!(
            DatePicker::make(Post::published_at).value(&unpublished),
            Value::Null
        );
    }

    #[test]
    fn a_password_is_never_read() {
        for field in [
            TextInput::password(Post::secret),
            TextInput::password(Post::token),
        ] {
            assert_eq!(field.value(&post()), "");
            assert_eq!(field.define(&request())["look"]["input"], "password");
            assert!(field.made && field.form.secret() && field.check().is_ok());
        }
    }

    #[test]
    fn a_switch_without_a_value_is_off() {
        assert_eq!(Toggle::make(Post::featured).value(&post()), false);
        assert_eq!(Checkbox::make(Post::featured).value(&post()), false);
        assert_eq!(Toggle::keyed("open").value(&()), false);
        let featured = Post {
            featured: Some(true),
            ..post()
        };
        assert_eq!(Toggle::make(Post::featured).value(&featured), true);
    }

    #[test]
    fn a_written_label_is_not_made() {
        let field = TextInput::make(Post::title).label("");
        assert_eq!((field.made, field.label), (false, ""));
        assert_eq!(field.define(&request())["label"], json!(""));
        assert_eq!(TextInput::keyed("").label, "");
    }
}
