//! Standalone read-only infolists for viewing a record.
use std::collections::BTreeMap;
use std::sync::Arc;

use laravel::http::Request;
use serde_json::{Map, Value, json};

use crate::column::TONES;
use crate::form::{Allow, Group, GroupParts, OneOf, Place, When};
use crate::resource::Read;
use crate::words::Words;

/// One item in a [`Resource::infolist`](crate::Resource::infolist): an [`Entry`] or a layout [`Group`].
pub enum InfolistItem<M> {
    Entry(Box<Entry<M>>),
    Group(Group<M, InfolistItem<M>>),
}

impl<M> From<Entry<M>> for InfolistItem<M> {
    fn from(entry: Entry<M>) -> Self {
        Self::Entry(Box::new(entry))
    }
}

impl<M> From<Group<M, InfolistItem<M>>> for InfolistItem<M> {
    fn from(group: Group<M, InfolistItem<M>>) -> Self {
        Self::Group(group)
    }
}

/// A list of entries and layout groups for [`Resource::infolist`](crate::Resource::infolist)
/// and shared groups such as [`section`](crate::section), [`fieldset`](crate::fieldset),
/// and [`grid`](crate::grid).
#[macro_export]
macro_rules! infolist_items {
    ($($item:expr),* $(,)?) => { vec![$($crate::InfolistItem::from($item)),*] };
}

/// One read-only entry in a resource's infolist.
pub struct Entry<M> {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) kind: &'static str,
    pub(crate) read: Read<M>,
    pub(crate) look: Map<String, Value>,
    pub(crate) colors: BTreeMap<&'static str, &'static str>,
    pub(crate) labels: BTreeMap<&'static str, &'static str>,
    pub(crate) icon: &'static str,
    pub(crate) true_icon: &'static str,
    pub(crate) false_icon: &'static str,
    pub(crate) visible: Vec<When>,
    pub(crate) see: Option<Allow>,
    pub(crate) entries: Option<Arc<Vec<Entry<()>>>>,
    /// The label was made from the key, so the visitor's language may have its own: see
    /// [`Words::label`].
    pub(crate) made: bool,
}

pub(crate) fn entry<M, V: Into<Value>>(
    kind: &'static str,
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Entry<M> {
    Entry {
        key,
        label,
        kind,
        read: Arc::new(move |m| read(m).into()),
        look: Map::new(),
        colors: BTreeMap::new(),
        labels: BTreeMap::new(),
        icon: "",
        true_icon: "",
        false_icon: "",
        visible: Vec::new(),
        see: None,
        entries: None,
        made: false,
    }
}

/// Shows a value as text in an infolist.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`TextEntry`](crate::TextEntry).
pub fn text_entry<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Entry<M> {
    entry("text", key, label, read)
}

/// Shows a value as a badge in an infolist.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`BadgeEntry`](crate::BadgeEntry).
pub fn badge_entry<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Entry<M> {
    entry("badge", key, label, read)
}

/// Shows a boolean value as a check or cross in an infolist.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`BoolEntry`](crate::BoolEntry).
pub fn bool_entry<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Entry<M> {
    entry("boolean", key, label, read)
}

/// Shows an icon in an infolist.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`IconEntry`](crate::IconEntry).
pub fn icon_entry<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Entry<M> {
    entry("icon", key, label, read)
}

/// Shows a picture in an infolist.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`ImageEntry`](crate::ImageEntry).
pub fn image_entry<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Entry<M> {
    entry("image", key, label, read)
}

/// Shows a CSS color swatch in an infolist.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`ColorEntry`](crate::ColorEntry).
pub fn color_entry<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Entry<M> {
    entry("color", key, label, read)
}

/// Shows a map of string keys to values in an infolist.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`KeyValueEntry`](crate::KeyValueEntry).
pub fn key_value_entry<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Entry<M> {
    entry("keyvalue", key, label, read)
}

/// Renders Markdown prose in an infolist.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`MarkdownEntry`](crate::MarkdownEntry).
pub fn markdown_entry<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Entry<M> {
    entry("markdown", key, label, read)
}

/// Renders sanitized rich HTML prose in an infolist.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`RichEntry`](crate::RichEntry).
pub fn rich_entry<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Entry<M> {
    entry("rich", key, label, read)
}

/// Shows formatted source code in an infolist.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`CodeEntry`](crate::CodeEntry).
pub fn code_entry<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Entry<M> {
    entry("code", key, label, read)
}

/// Shows a repeatable list of structured items, each using `entries`.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`RepeatableEntry`](crate::RepeatableEntry).
pub fn repeatable_entry<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    entries: impl IntoIterator<Item = Entry<()>>,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Entry<M> {
    let mut made = entry("repeatable", key, label, read);
    made.entries = Some(Arc::new(entries.into_iter().collect()));
    made
}

impl<M> Entry<M> {
    /// Replaces the label made from the entry's key.
    pub fn label(mut self, label: &'static str) -> Self {
        self.label = label;
        self.made = false;
        self
    }

    /// The entry's label in the visitor's language: one made from the key is looked up, one
    /// written with [`label`](Entry::label) or a function's label is shown as written.
    pub(crate) fn label_in(&self, words: &Words) -> String {
        words.label(self.key, self.label, self.made)
    }

    fn set(mut self, name: &str, value: impl Into<Value>) -> Self {
        self.look.insert(name.into(), value.into());
        self
    }

    /// Shows a time as a date in the visitor's language and time zone.
    pub fn date(self) -> Self {
        self.set("format", "date")
    }

    /// Shows a time as a date and time of day.
    pub fn date_time(self) -> Self {
        self.set("format", "datetime")
    }

    /// Shows the time of day.
    pub fn time(self) -> Self {
        self.set("format", "time")
    }

    /// Shows how long ago a time was, such as "3 days ago".
    pub fn since(self) -> Self {
        self.set("format", "since")
    }

    /// Shows a number with `decimals` decimal places.
    pub fn number(self, decimals: u8) -> Self {
        let entry = self.set("format", "number");
        if decimals == 0 {
            return entry;
        }
        entry.set("decimals", decimals)
    }

    /// Shows an amount in a currency, such as `EUR`.
    pub fn money(self, currency: &'static str) -> Self {
        self.set("format", "money").set("currency", currency)
    }

    /// Marks the monetary amount as being in minor units (cents).
    pub fn cents(self) -> Self {
        self.set("cents", true)
    }

    /// Text before the value.
    pub fn prefix(self, text: &'static str) -> Self {
        self.set("prefix", text)
    }

    /// Text after the value.
    pub fn suffix(self, text: &'static str) -> Self {
        self.set("suffix", text)
    }

    /// Truncates text after `n` characters, showing the full text in a tooltip.
    pub fn limit(self, n: u32) -> Self {
        self.set("limit", n)
    }

    /// Copies the value to the clipboard when clicked.
    pub fn copyable(self) -> Self {
        self.set("copyable", true)
    }

    /// Text shown when the entry has no value.
    pub fn placeholder(self, text: &'static str) -> Self {
        self.set("placeholder", text)
    }

    /// Tooltip shown on hover.
    pub fn tooltip(self, text: &'static str) -> Self {
        self.set("tooltip", text)
    }

    /// Maps values to tones, on a badge, an icon or a true-or-false entry (`"true"`, `"false"`).
    pub fn colors(
        mut self,
        colors: impl IntoIterator<Item = (&'static str, &'static str)>,
    ) -> Self {
        self.colors = colors.into_iter().collect();
        self
    }

    /// Maps raw values to display labels, on a badge, an icon or a true-or-false entry.
    pub fn labels(
        mut self,
        labels: impl IntoIterator<Item = (&'static str, &'static str)>,
    ) -> Self {
        self.labels = labels.into_iter().collect();
        self
    }

    /// Displays an image as a circle.
    pub fn round(self) -> Self {
        self.set("round", true)
    }

    /// Sets the height of an image in pixels.
    pub fn size(self, pixels: u32) -> Self {
        self.set("size", pixels)
    }

    /// Shows an icon beside the value.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = name;
        self
    }

    /// Sets the color tone of the entry's icon.
    pub fn icon_color(self, color: &'static str) -> Self {
        self.set("iconColor", color)
    }

    /// Sets the color of a badge or an icon entry.
    pub fn tone(self, color: &'static str) -> Self {
        self.set("color", color)
    }

    /// How many columns of the surrounding grid the entry spans (1 to 12).
    pub fn span(self, n: u8) -> Self {
        self.set("span", n)
    }

    /// Spans all columns of the surrounding grid.
    pub fn span_full(self) -> Self {
        self.set("span", -1)
    }

    /// How many columns a repeatable entry uses internally (1 to 12).
    pub fn columns(self, n: u8) -> Self {
        self.set("columns", n)
    }

    /// Renders a list of values of a text or badge entry as bullet points.
    pub fn bulleted(self) -> Self {
        self.set("bulleted", true)
    }

    /// Custom icon shown for `true` in a [`BoolEntry`](crate::BoolEntry).
    pub fn true_icon(mut self, name: &'static str) -> Self {
        self.true_icon = name;
        self
    }

    /// Custom icon shown for `false` in a [`BoolEntry`](crate::BoolEntry).
    pub fn false_icon(mut self, name: &'static str) -> Self {
        self.false_icon = name;
        self
    }

    /// Shows this entry only while `field` has one of `values` (or any value with [`FILLED`](crate::FILLED)).
    pub fn visible_when(mut self, field: &'static str, values: impl OneOf) -> Self {
        self.visible.push(When {
            field,
            values: values.values(),
            not: false,
        });
        self
    }

    /// Hides this entry while `field` has one of `values` (or any value with [`FILLED`](crate::FILLED)).
    pub fn hidden_when(mut self, field: &'static str, values: impl OneOf) -> Self {
        self.visible.push(When {
            field,
            values: values.values(),
            not: true,
        });
        self
    }

    /// Decides whether `request` may see this entry.
    pub fn allow_see(mut self, check: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Self {
        self.see = Some(Arc::new(check));
        self
    }

    pub(crate) fn seen(&self, request: &Request) -> bool {
        self.see.as_ref().is_none_or(|f| f(request))
    }

    pub(crate) fn value(&self, m: &M) -> Value {
        (self.read)(m)
    }

    pub(crate) fn icons(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        for icon in [self.icon, self.true_icon, self.false_icon] {
            if !icon.is_empty() {
                out.push(icon);
            }
        }
        if let Some(sub) = &self.entries {
            for e in sub.iter() {
                out.extend(e.icons());
            }
        }
        out
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        let l = &self.look;
        let fail = |problem: &str| Err(format!("larakit: entry {}: {problem}", self.key));
        if self.key.is_empty() {
            return Err("larakit: infolist entry needs a non-empty key".into());
        }
        if let Some(code) = l.get("currency").and_then(Value::as_str)
            && !(code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()))
        {
            return fail("a currency has three capital letters, such as EUR");
        }
        if l.contains_key("cents") && l.get("format").and_then(Value::as_str) != Some("money") {
            return fail("only money is in cents");
        }
        let number = |name: &str| l.get(name).and_then(Value::as_u64).unwrap_or(0);
        if number("decimals") > 20 {
            return fail("the decimals must be from 0 to 20");
        }
        if number("size") > 1000 {
            return fail("a size can't be over 1000 pixels");
        }
        if self.kind != "image" && l.contains_key("round") {
            return fail("only an image entry can be round");
        }
        if self.kind != "image" && l.contains_key("size") {
            return fail("only an image entry can have a size");
        }
        if l.contains_key("format") && !["text", "badge"].contains(&self.kind) {
            return fail("only a text or badge entry has a format");
        }
        if !self.colors.is_empty() && !["badge", "icon", "boolean"].contains(&self.kind) {
            return fail("only a badge, icon, or boolean entry has colors");
        }
        if !self.labels.is_empty() && !["badge", "icon", "boolean"].contains(&self.kind) {
            return fail("only a badge, icon, or boolean entry has labels");
        }
        if l.contains_key("color") && !["badge", "icon"].contains(&self.kind) {
            return fail("only a badge or icon entry has a tone");
        }
        if l.contains_key("bulleted") && !["text", "badge"].contains(&self.kind) {
            return fail("only a text or badge entry can be bulleted");
        }
        if (!self.true_icon.is_empty() || !self.false_icon.is_empty())
            && self.kind != "boolean"
            && self.kind != "icon"
        {
            return fail("only a boolean or icon entry has a true or false icon");
        }
        for color in self
            .colors
            .values()
            .copied()
            .chain(l.get("iconColor").and_then(Value::as_str))
            .chain(l.get("color").and_then(Value::as_str))
        {
            if !TONES.contains(&color) {
                return fail(&format!("there is no color {color:?}"));
            }
        }
        if let Some(span) = l.get("span").and_then(Value::as_i64)
            && span != -1
            && !(1..=12).contains(&span)
        {
            return fail("there are from 1 to 12 columns");
        }
        if let Some(cols) = l.get("columns").and_then(Value::as_i64)
            && !(1..=12).contains(&cols)
        {
            return fail("there are from 1 to 12 columns");
        }
        if self.kind == "repeatable" || self.entries.is_some() {
            if self.kind != "repeatable" {
                return fail("only a repeatable entry has sub-entries");
            }
            let Some(children) = &self.entries else {
                return fail("repeatable entry must have at least one sub-entry");
            };
            if children.is_empty() {
                return fail("repeatable entry must have at least one sub-entry");
            }
            let child_keys: Vec<&str> = children.iter().map(|c| c.key).collect();
            for (i, child) in children.iter().enumerate() {
                if child.key.is_empty() || child_keys[..i].contains(&child.key) {
                    return fail("repeatable sub-entries must have unique non-empty keys");
                }
                if child.kind == "repeatable" || child.entries.is_some() {
                    return fail("repeatable entry cannot contain a nested repeatable entry");
                }
                child.check()?;
                When::check(&child.visible, child.key, &child_keys)?;
            }
        }
        Ok(())
    }

    pub(crate) fn define(&self, request: &Request) -> Value {
        let mut v = json!({
            "key": self.key,
            "label": self.label_in(&crate::words::of(request)),
            "type": self.kind,
        });
        let mut look = self.look.clone();
        if !self.labels.is_empty() {
            look.insert("labels".into(), json!(self.labels));
        }
        if !self.colors.is_empty() {
            look.insert("colors".into(), json!(self.colors));
        }
        if !self.icon.is_empty() {
            look.insert("icon".into(), json!(self.icon));
        }
        let mut icons = Map::new();
        for (on, icon) in [("true", self.true_icon), ("false", self.false_icon)] {
            if !icon.is_empty() {
                icons.insert(on.into(), json!(icon));
            }
        }
        if !icons.is_empty() {
            look.insert("icons".into(), Value::Object(icons));
        }
        if let Some(sub) = &self.entries {
            let defined: Vec<Value> = sub
                .iter()
                .filter(|e| e.seen(request))
                .map(|e| e.define(request))
                .collect();
            look.insert("fields".into(), Value::Array(defined));
        }
        if !look.is_empty() {
            v["look"] = Value::Object(look);
        }
        if !self.visible.is_empty() {
            v["visibleWhen"] = When::define(&self.visible);
        }
        v
    }
}

/// Flattens `items` into `entries` and returns the layout tree.
pub(crate) fn layout_infolist<M>(
    items: Vec<InfolistItem<M>>,
    entries: &mut Vec<Entry<M>>,
) -> Vec<Place> {
    items
        .into_iter()
        .map(|item| match item {
            InfolistItem::Entry(e) => {
                let key = e.key;
                entries.push(*e);
                Place::Field(key)
            }
            InfolistItem::Group(g) => {
                let GroupParts {
                    kind,
                    heading,
                    icon,
                    set,
                    visible,
                    wrong,
                    items,
                } = g.into_parts();
                Place::Group {
                    kind,
                    heading,
                    icon,
                    set,
                    visible,
                    wrong,
                    items: layout_infolist(items, entries),
                }
            }
        })
        .collect()
}

/// Validates infolist entries, layout groups, and visibility references.
pub(crate) fn check_infolist<M>(
    name: &str,
    entries: &[Entry<M>],
    places: &[Place],
    opts: &Map<String, Value>,
) -> Result<(), String> {
    if let Some(cols) = opts.get("columns").and_then(Value::as_i64)
        && !(1..=12).contains(&cols)
    {
        return Err(format!(
            "larakit: {name}: an infolist has from 1 to 12 columns"
        ));
    }
    let keys: Vec<&str> = entries.iter().map(|e| e.key).collect();
    for (i, e) in entries.iter().enumerate() {
        if keys[..i].contains(&e.key) {
            return Err(format!("larakit: {name} has two entries named {}", e.key));
        }
        e.check()?;
        When::check(&e.visible, e.key, &keys)?;
    }
    Place::check(places, &keys)
}
