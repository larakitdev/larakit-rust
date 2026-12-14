use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::resource::{Column, Read};
use crate::words::Words;

pub(crate) const TONES: [&str; 12] = [
    "gray", "primary", "info", "success", "warning", "danger", "indigo", "purple", "rose",
    "orange", "teal", "cyan",
];
pub(crate) const BUTTON_VARIANTS: [&str; 5] = ["solid", "soft", "outline", "ghost", "link"];
pub(crate) const TOGGLE_VARIANTS: [&str; 3] = ["solid", "soft", "outline"];
pub(crate) const BUTTON_SIZES: [&str; 4] = ["xs", "sm", "md", "lg"];

/// How a column shows its value.
pub(crate) struct Look<M> {
    settings: Map<String, Value>,
    colors: BTreeMap<&'static str, &'static str>,
    labels: BTreeMap<&'static str, &'static str>,
    pub(crate) icon: &'static str,
    icon_colors: BTreeMap<&'static str, &'static str>,
    below: Option<Read<M>>,
}

impl<M> Default for Look<M> {
    fn default() -> Self {
        Self {
            settings: Map::new(),
            colors: BTreeMap::new(),
            labels: BTreeMap::new(),
            icon: "",
            icon_colors: BTreeMap::new(),
            below: None,
        }
    }
}

impl<M, K> Column<M, K> {
    fn set(mut self, name: &str, value: impl Into<Value>) -> Self {
        self.look.settings.insert(name.into(), value.into());
        self
    }

    /// Shows a time as a date, in the visitor's language and time zone.
    pub fn date(self) -> Self {
        self.set("format", "date")
    }

    /// Shows a time as a date and a time of day.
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

    /// Shows a number in the visitor's language with this many decimals.
    pub fn number(self, decimals: u8) -> Self {
        let column = self.set("format", "number");
        if decimals == 0 {
            return column;
        }
        column.set("decimals", decimals)
    }

    /// Shows an amount in a currency, such as `EUR`.
    pub fn money(self, currency: &'static str) -> Self {
        self.set("format", "money").set("currency", currency)
    }

    /// Says that the amount of [`Column::money`] is in cents, the smallest unit of its currency:
    /// 1999 is €19.99. The browser divides it by 100, or by what the currency has, such as 1 for JPY.
    pub fn cents(self) -> Self {
        self.set("cents", true)
    }

    /// Text before a value.
    pub fn prefix(self, text: &'static str) -> Self {
        self.set("prefix", text)
    }

    /// Text after a value.
    pub fn suffix(self, text: &'static str) -> Self {
        self.set("suffix", text)
    }

    /// Cuts a text after `n` letters. The whole text is in its tooltip.
    pub fn limit(self, n: u32) -> Self {
        self.set("limit", n)
    }

    /// Puts the column in the middle.
    pub fn center(self) -> Self {
        self.set("align", "center")
    }

    /// Puts the column at the end, which suits numbers.
    pub fn end(self) -> Self {
        self.set("align", "end")
    }

    /// Keeps a value on one line.
    pub fn no_wrap(self) -> Self {
        self.set("noWrap", true)
    }

    /// Copies the value when a user clicks it.
    pub fn copyable(self) -> Self {
        self.set("copyable", true)
    }

    /// Shows small text below the value.
    pub fn description<V: Into<Value>>(
        mut self,
        read: impl Fn(&M) -> V + Send + Sync + 'static,
    ) -> Self {
        self.look.below = Some(std::sync::Arc::new(move |m| read(m).into()));
        self.set("description", true)
    }

    /// Lets users hide the column.
    pub fn toggleable(self) -> Self {
        self.set("toggleable", true)
    }

    /// Hides the column until a user shows it.
    pub fn hidden(self) -> Self {
        self.set("toggleable", true).set("hidden", true)
    }

    /// Text that is shown when the mouse is on the value.
    pub fn tooltip(self, text: &'static str) -> Self {
        self.set("tooltip", text)
    }

    /// Text that is shown when there is no value.
    pub fn placeholder(self, text: &'static str) -> Self {
        self.set("placeholder", text)
    }

    /// Sets a badge's color for each value: gray, primary, info, success, warning or danger.
    pub fn colors(
        mut self,
        colors: impl IntoIterator<Item = (&'static str, &'static str)>,
    ) -> Self {
        self.look.colors = colors.into_iter().collect();
        self
    }

    /// Sets the text a badge shows for each value, such as Shipped for shipped. A badge of a
    /// field with options already shows their labels.
    pub fn labels(
        mut self,
        labels: impl IntoIterator<Item = (&'static str, &'static str)>,
    ) -> Self {
        self.look.labels = labels.into_iter().collect();
        self
    }

    /// Shows a picture as a circle.
    pub fn round(self) -> Self {
        self.set("round", true)
    }

    /// The height of a picture in pixels.
    pub fn size(self, pixels: u32) -> Self {
        self.set("size", pixels)
    }

    /// Shows an icon beside the column's value.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.look.icon = name;
        self
    }

    /// Places the column's icon after the value instead of before it.
    pub fn icon_after(self) -> Self {
        self.set("iconAfter", true)
    }

    /// Maps cell values to icon color tones (e.g. `"success"`, `"warning"`, `"danger"`).
    pub fn icon_colors(
        mut self,
        colors: impl IntoIterator<Item = (&'static str, &'static str)>,
    ) -> Self {
        self.look.icon_colors = colors.into_iter().collect();
        self
    }

    /// Marks the column as sortable in memory (for [`DataResource`](crate::DataResource)).
    pub fn can_sort(mut self) -> Self {
        self.data_sortable = true;
        self
    }

    /// Marks the column as searchable in memory (for [`DataResource`](crate::DataResource)).
    pub fn can_search(mut self) -> Self {
        self.data_searchable = true;
        self
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        self.custom.check(&format!("column {}", self.key))?;
        let l = &self.look.settings;
        let fail = |problem: &str| Err(format!("larakit: column {}: {problem}", self.key));
        if let Some(problem) = self.problem {
            return fail(problem);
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
        if self.kind != "image" && (l.contains_key("round") || l.contains_key("size")) {
            return fail("only a picture can be round or have a size");
        }
        if l.contains_key("format") && self.kind != "text" && self.kind != "badge" {
            return fail("only a text or a badge has a format");
        }
        if !self.look.labels.is_empty() && self.kind != "badge" {
            return fail("only a badge has labels");
        }
        if !self.look.colors.is_empty() && self.kind != "badge" {
            return fail("only a badge has colors");
        }
        if l.contains_key("iconAfter") && self.look.icon.is_empty() {
            return fail("icon_after needs an icon");
        }
        if let Some(color) = self.look.colors.values().find(|c| !TONES.contains(c)) {
            return fail(&format!("there is no color {color:?}"));
        }
        if let Some(color) = self.look.icon_colors.values().find(|c| !TONES.contains(c)) {
            return fail(&format!("there is no color {color:?}"));
        }
        for (i, summary) in self.summaries.iter().enumerate() {
            summary.check(self.key)?;
            if self.summaries[..i].iter().any(|s| s.kind == summary.kind) {
                return fail(&format!("duplicate summary {:?}", summary.kind.as_str()));
            }
        }
        if let Some(editable) = &self.editable {
            editable.check(self.key)?;
        }
        Ok(())
    }

    /// The column's label in the visitor's language: one made from the key is looked up, one
    /// written with [`label`](Column::label) or a constructor's label is shown as written.
    pub(crate) fn label_in(&self, words: &Words) -> String {
        if self.made {
            words.label(self.key, self.label)
        } else {
            self.label.to_owned()
        }
    }

    pub(crate) fn define(&self, words: &Words) -> Value {
        let mut v = json!({ "key": self.key, "label": self.label_in(words), "type": self.kind });
        if let Some(v) = v.as_object_mut() {
            self.custom.define(v);
        }
        let mut look = self.look.settings.clone();
        if !self.look.labels.is_empty() {
            look.insert("labels".into(), json!(self.look.labels));
        }
        if !self.look.colors.is_empty() {
            look.insert("colors".into(), json!(self.look.colors));
        }
        if !self.look.icon.is_empty() {
            look.insert("icon".into(), json!(self.look.icon));
        }
        if !self.look.icon_colors.is_empty() {
            look.insert("iconColors".into(), json!(self.look.icon_colors));
        }
        if !look.is_empty() {
            v["look"] = Value::Object(look);
        }
        if !self.summaries.is_empty() {
            v["summaries"] = self
                .summaries
                .iter()
                .map(crate::resource::Summary::define)
                .collect();
        }
        if let Some(editable) = &self.editable {
            v["editable"] = editable.define();
        }
        v
    }

    /// Adds what the column shows of `m`.
    pub(crate) fn put(&self, cells: &mut Map<String, Value>, m: &M) {
        cells.insert(self.key.into(), (self.read)(m));
        if let Some(read) = &self.look.below {
            cells.insert(format!("{}:description", self.key), read(m));
        }
    }

    pub(crate) fn label_for(&self, raw: &str) -> Option<&'static str> {
        self.look.labels.get(raw).copied()
    }
}

pub(crate) fn cells<M>(columns: &[Column<M>], m: &M) -> Map<String, Value> {
    let mut cells = Map::new();
    for c in columns {
        c.put(&mut cells, m);
    }
    cells
}
