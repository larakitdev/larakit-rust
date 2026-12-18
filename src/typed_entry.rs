//! Infolist entries made from a model's columns or from a key. See [`TextEntry`].

use laravel::model::Column as ModelColumn;
use serde::Serialize;
use serde_json::Value;

use crate::choice::nothing;
use crate::infolist::{Entry, entry, repeatable_entry};
use crate::typed_column::{YesOrNo, json_of, label_of};

/// Shows a value as text in an infolist. Every entry has a type such as this one, which names
/// the entry once:
///
/// - `make` takes a column of the model. The key is the column's name.
/// - `keyed` takes a key, for the items of a [`RepeatableEntry`].
/// - `computed` takes a key and a closure, for a value no single column holds.
///
/// ```no_run
/// # use laravel::db::Json;
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub title: String, pub sku: String, pub featured: bool, pub lines: Json<Vec<String>> }
/// use larakit::{BoolEntry, InfolistItem, RepeatableEntry, TextEntry, infolist_items};
///
/// let infolist: Vec<InfolistItem<Post>> = infolist_items![
///     TextEntry::make(Post::title),
///     TextEntry::make(Post::sku).label("SKU").copyable(),
///     BoolEntry::make(Post::featured),
///     TextEntry::computed("shout", |p: &Post| p.title.to_uppercase()),
///     RepeatableEntry::make(Post::lines, [TextEntry::keyed("sku")]),
/// ];
/// ```
///
/// The label is made from the key: `published_at` is shown as "Published at", or as the panel's
/// text `labels.published_at` in the visitor's language when there is one, unless
/// [`Entry::label`] says otherwise. The compiler checks that a column belongs to the infolist's
/// model, and that a [`BoolEntry`] shows a yes or no:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub title: String }
/// use larakit::{BoolEntry, InfolistItem, infolist_items};
///
/// let infolist: Vec<InfolistItem<Post>> = infolist_items![BoolEntry::make(Post::title)];
/// ```
pub struct TextEntry;

/// Shows a value as a badge in an infolist.
pub struct BadgeEntry;

/// Shows a yes or no as a check or a cross in an infolist.
pub struct BoolEntry;

/// Shows an icon in an infolist.
pub struct IconEntry;

/// Shows a picture in an infolist. The value is its address.
pub struct ImageEntry;

/// Shows a CSS color swatch in an infolist.
pub struct ColorEntry;

/// Shows a map of string keys to values in an infolist.
pub struct KeyValueEntry;

/// Renders Markdown prose in an infolist.
pub struct MarkdownEntry;

/// Renders sanitized rich HTML prose in an infolist.
pub struct RichEntry;

/// Shows formatted source code in an infolist.
pub struct CodeEntry;

/// The constructors of entries that take nothing but a column, a key or a closure. A trait after
/// the kind limits the columns that `make` takes.
macro_rules! constructors {
    ($($name:ident $kind:literal $(: $limit:ident)?;)*) => { $(
        impl $name {
            /// Shows `column`.
            pub fn make<M: 'static, T: Serialize + 'static $(+ $limit)?>(
                column: ModelColumn<M, T>,
            ) -> Entry<M> {
                Self::computed(column.name(), json_of(column))
            }

            /// Shows the value `key` of an item of a [`RepeatableEntry`].
            pub fn keyed(key: &'static str) -> Entry<()> {
                Self::computed(key, nothing)
            }

            /// Shows a value that no single column holds.
            pub fn computed<M, V: Into<Value>>(
                key: &'static str,
                read: impl Fn(&M) -> V + Send + Sync + 'static,
            ) -> Entry<M> {
                made(entry($kind, key, label_of(key), read))
            }
        }
    )* };
}

constructors! {
    TextEntry "text";
    BadgeEntry "badge";
    BoolEntry "boolean": YesOrNo;
    IconEntry "icon";
    ImageEntry "image";
    ColorEntry "color";
    KeyValueEntry "keyvalue";
    MarkdownEntry "markdown";
    RichEntry "rich";
    CodeEntry "code";
}

/// Shows a list of structured items, each with its own `entries`, which are named with `keyed`:
/// `RepeatableEntry::make(Order::items, [TextEntry::keyed("sku")])`. A list can't be inside a list, so
/// there is no `keyed`.
pub struct RepeatableEntry;

impl RepeatableEntry {
    /// Shows the list that `column` holds.
    pub fn make<M: 'static, T: Serialize + 'static>(
        column: ModelColumn<M, T>,
        entries: impl IntoIterator<Item = Entry<()>>,
    ) -> Entry<M> {
        Self::computed(column.name(), entries, json_of(column))
    }

    /// Shows a list that no single column holds.
    pub fn computed<M, V: Into<Value>>(
        key: &'static str,
        entries: impl IntoIterator<Item = Entry<()>>,
        read: impl Fn(&M) -> V + Send + Sync + 'static,
    ) -> Entry<M> {
        made(repeatable_entry(key, label_of(key), entries, read))
    }
}

/// Says that the entry's label was made from its key.
fn made<M>(mut entry: Entry<M>) -> Entry<M> {
    entry.made = true;
    entry
}

#[cfg(test)]
mod tests {
    use laravel::db::Json;
    use laravel::http::Request;
    use laravel::model::model;
    use serde_json::{Value, json};

    use super::*;
    use crate::{Entry, bool_entry, repeatable_entry, text_entry};

    #[model]
    pub struct Post {
        pub id: i64,
        pub title: String,
        pub featured: Option<bool>,
        pub items: Json<Vec<i64>>,
    }

    fn post() -> Post {
        Post {
            id: 1,
            title: "a".into(),
            featured: None,
            items: Json(vec![1, 2]),
            __connection: Default::default(),
        }
    }

    fn request() -> Request {
        Request::from_http(laravel::axum::http::Request::new(
            laravel::axum::body::Body::empty(),
        ))
    }

    /// The kind, key and label of an entry whose label was made from its key.
    #[track_caller]
    fn named<M>(entry: &Entry<M>, kind: &str, key: &str, label: &str) {
        assert!(entry.made, "{kind} {key}: the label is made");
        assert_eq!((entry.kind, entry.key, entry.label), (kind, key, label));
    }

    macro_rules! named_once {
        ($($type:ident $kind:literal),* $(,)?) => { $(
            named(&$type::make(Post::title), $kind, "title", "Title");
            named(&$type::keyed("unit_price"), $kind, "unit_price", "Unit price");
            named(&$type::computed("user.name", |p: &Post| p.title.clone()), $kind, "user.name", "User name");
        )* };
    }

    #[test]
    fn every_entry_is_named_once() {
        named_once!(
            TextEntry "text", BadgeEntry "badge", IconEntry "icon", ImageEntry "image",
            ColorEntry "color", KeyValueEntry "keyvalue", MarkdownEntry "markdown",
            RichEntry "rich", CodeEntry "code",
        );
        named(
            &BoolEntry::make(Post::featured),
            "boolean",
            "featured",
            "Featured",
        );
        named(
            &BoolEntry::keyed("is_open"),
            "boolean",
            "is_open",
            "Is open",
        );
        named(
            &BoolEntry::computed("new", |p: &Post| p.id > 1),
            "boolean",
            "new",
            "New",
        );

        let sku = || [TextEntry::keyed("sku")];
        named(
            &RepeatableEntry::make(Post::items, sku()),
            "repeatable",
            "items",
            "Items",
        );
        named(
            &RepeatableEntry::computed("items", sku(), |p: &Post| p.items.0.clone()),
            "repeatable",
            "items",
            "Items",
        );
    }

    #[test]
    fn the_old_and_the_new_form_give_the_same_json() {
        #[track_caller]
        fn same(old: Entry<Post>, new: Entry<Post>) {
            assert_eq!(old.define(&request()), new.define(&request()));
            assert_eq!(old.value(&post()), new.value(&post()));
        }
        same(
            text_entry("title", "Headline", |p: &Post| p.title.clone()),
            TextEntry::make(Post::title).label("Headline"),
        );
        same(
            bool_entry("featured", "Featured", |p: &Post| p.featured),
            BoolEntry::make(Post::featured),
        );
        same(
            repeatable_entry(
                "items",
                "Items",
                [text_entry("sku", "Sku", crate::nothing)],
                |p: &Post| p.items.0.clone(),
            ),
            RepeatableEntry::make(Post::items, [TextEntry::keyed("sku")]),
        );
    }

    #[test]
    fn a_yes_or_no_without_a_value_stays_empty() {
        assert_eq!(BoolEntry::make(Post::featured).value(&post()), Value::Null);
    }

    #[test]
    fn a_written_label_is_not_made() {
        let entry = TextEntry::make(Post::title).label("");
        assert_eq!((entry.made, entry.label), (false, ""));
        assert_eq!(entry.define(&request())["label"], json!(""));
    }
}
