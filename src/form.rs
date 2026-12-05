use std::sync::Arc;

use laravel::http::Request;
use laravel::model::Model;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use crate::choice::Choice;
use crate::column::TONES;
use crate::resource::{Field, Resource, field, select};

/// The form for a new record.
pub const CREATE: &str = "create";
/// The form for a record that is already there.
pub const EDIT: &str = "edit";
/// For conditions such as [`Field::visible_when`]: the other field has any value.
pub const FILLED: [&str; 0] = [];

const FORMS: [&str; 2] = [CREATE, EDIT];

/// Evaluated in the browser.
#[derive(Clone)]
pub(crate) struct When {
    field: &'static str,
    values: Vec<&'static str>,
    not: bool,
}

impl When {
    fn define(list: &[Self]) -> Value {
        list.iter()
            .map(|w| {
                let mut v = json!({ "field": w.field });
                if !w.values.is_empty() {
                    v["values"] = json!(w.values);
                }
                if w.not {
                    v["not"] = json!(true);
                }
                v
            })
            .collect()
    }

    fn check(list: &[Self], name: &str, keys: &[&str]) -> Result<(), String> {
        match list.iter().find(|w| !keys.contains(&w.field)) {
            Some(w) => Err(format!(
                "larakit: field {name} depends on {:?}, which is not a field of the form",
                w.field
            )),
            None => Ok(()),
        }
    }
}

/// One value, or several of which any will do.
pub trait OneOf {
    fn values(self) -> Vec<&'static str>;
}

impl OneOf for &'static str {
    fn values(self) -> Vec<&'static str> {
        vec![self]
    }
}

impl<const N: usize> OneOf for [&'static str; N] {
    fn values(self) -> Vec<&'static str> {
        self.into()
    }
}

type Allow = Arc<dyn Fn(&Request) -> bool + Send + Sync>;

/// How a field looks, and who may see and change it.
#[derive(Clone, Default)]
pub(crate) struct Form {
    visible: Vec<When>,
    needed: Vec<When>,
    locked: Vec<When>,
    hidden: Vec<&'static str>,
    disabled: Vec<&'static str>,
    look: Map<String, Value>,
    see: Option<Allow>,
    change: Option<Allow>,
}

impl Form {
    /// Whether this visitor sees the field in a form.
    pub fn seen(&self, form: &str, request: &Request) -> bool {
        !self.hidden.contains(&form) && self.see.as_ref().is_none_or(|f| f(request))
    }

    /// Whether this visitor may change the field in a form.
    pub fn open(&self, form: &str, request: &Request) -> bool {
        self.seen(form, request)
            && !self.disabled.contains(&form)
            && self.change.as_ref().is_none_or(|f| f(request))
    }

    pub fn nowhere(&self, request: &Request) -> bool {
        !FORMS.iter().any(|f| self.seen(f, request))
    }

    pub fn input(&self) -> &str {
        self.look.get("input").and_then(Value::as_str).unwrap_or("")
    }

    pub fn secret(&self) -> bool {
        self.input() == "password"
    }

    pub fn plain(&self) -> bool {
        self.see.is_none()
            && self.change.is_none()
            && self.hidden.is_empty()
            && self.disabled.is_empty()
    }

    pub fn define(&self, v: &mut Value, request: &Request) {
        for (key, list) in [
            ("visibleWhen", &self.visible),
            ("requiredWhen", &self.needed),
            ("disabledWhen", &self.locked),
        ] {
            if !list.is_empty() {
                v[key] = When::define(list);
            }
        }
        let (mut hidden, mut disabled) = (Vec::new(), Vec::new());
        for form in FORMS {
            if !self.seen(form, request) {
                hidden.push(form);
            } else if !self.open(form, request) {
                disabled.push(form);
            }
        }
        for (key, list) in [("hiddenOn", hidden), ("disabledOn", disabled)] {
            if !list.is_empty() {
                v[key] = json!(list);
            }
        }
        if !self.look.is_empty() {
            v["look"] = Value::Object(self.look.clone());
        }
    }

    pub fn check(&self, key: &str, kind: &str, default: bool) -> Result<(), String> {
        let fail = |text: &str| Err(format!("larakit: field {key}: {text}"));
        let has = |name: &str| self.look.contains_key(name);
        if kind != "text" && (has("input") || has("mask") || has("copyable")) {
            return fail("only a text input can have a type, a mask or a copy button");
        }
        if has("revealable") && !self.secret() {
            return fail("revealable needs password");
        }
        if self.secret() && (has("copyable") || default) {
            return fail("a password can't be copied or have a default");
        }
        let within = |name: &str, low: i64| {
            let n = self.look.get(name).and_then(Value::as_i64);
            n.is_none_or(|n| (low..=12).contains(&n))
        };
        if !within("span", -1) || !within("columns", 1) {
            return fail("there are from 1 to 12 columns");
        }
        if kind != "textarea" && (has("rows") || has("autosize")) {
            return fail("only a textarea has rows");
        }
        if has("toolbar") && kind != "rich" {
            return fail("only a rich editor has a toolbar");
        }
        let colors = self.look.get("colors").and_then(Value::as_object);
        let all = colors
            .into_iter()
            .flat_map(|c| c.values())
            .chain(self.look.get("onColor"))
            .chain(self.look.get("offColor"));
        for color in all.filter_map(Value::as_str) {
            if !TONES.contains(&color) {
                return fail(&format!("there is no color {color}"));
            }
        }
        if self
            .hidden
            .iter()
            .chain(&self.disabled)
            .any(|f| !FORMS.contains(f))
        {
            return fail("a form is for create or edit");
        }
        Ok(())
    }
}

/// What a form consists of: a field or a group of them. [`items!`](crate::items) makes a list.
pub enum Item<M> {
    Field(Box<Field<M>>),
    Group(Group<M>),
}

impl<M> From<Field<M>> for Item<M> {
    fn from(field: Field<M>) -> Self {
        Self::Field(Box::new(field))
    }
}

impl<M> From<Group<M>> for Item<M> {
    fn from(group: Group<M>) -> Self {
        Self::Group(group)
    }
}

/// A list of fields and groups, for [`Resource::form`], [`section`], [`fieldset`] and [`grid`].
#[macro_export]
macro_rules! items {
    ($($item:expr),* $(,)?) => { vec![$($crate::Item::from($item)),*] };
}

/// Arranges fields.
pub struct Group<M> {
    kind: &'static str,
    heading: &'static str,
    set: Map<String, Value>,
    visible: Vec<When>,
    items: Vec<Item<M>>,
}

fn group<M, I: Into<Item<M>>>(
    kind: &'static str,
    heading: &'static str,
    items: impl IntoIterator<Item = I>,
) -> Group<M> {
    Group {
        kind,
        heading,
        set: Map::new(),
        visible: Vec::new(),
        items: items.into_iter().map(Into::into).collect(),
    }
}

/// A card with a heading.
pub fn section<M, I: Into<Item<M>>>(
    heading: &'static str,
    items: impl IntoIterator<Item = I>,
) -> Group<M> {
    group("section", heading, items)
}

/// A border with a label.
pub fn fieldset<M, I: Into<Item<M>>>(
    label: &'static str,
    items: impl IntoIterator<Item = I>,
) -> Group<M> {
    group("fieldset", label, items)
}

/// Tabs, of which one is shown at a time. Each of them is a [`tab`].
pub fn tabs<M>(tabs: impl IntoIterator<Item = Group<M>>) -> Group<M> {
    group("tabs", "", tabs)
}

/// One tab of [`tabs`]. A tab with an error opens by itself.
pub fn tab<M, I: Into<Item<M>>>(
    label: &'static str,
    items: impl IntoIterator<Item = I>,
) -> Group<M> {
    group("tab", label, items)
}

/// Puts fields next to each other. On a phone they are below each other.
pub fn grid<M, I: Into<Item<M>>>(columns: u8, items: impl IntoIterator<Item = I>) -> Group<M> {
    group("grid", "", items).columns(columns)
}

impl<M> Group<M> {
    fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.set.insert(key.into(), value.into());
        self
    }

    /// Small text below the heading of a section.
    pub fn description(self, text: &'static str) -> Self {
        self.with("description", text)
    }

    /// How many fields are next to each other.
    pub fn columns(self, n: u8) -> Self {
        self.with("columns", n)
    }

    /// How many columns of the form around it the group takes.
    pub fn span(self, n: u8) -> Self {
        self.with("span", n)
    }

    /// Makes the group as wide as the form around it.
    pub fn span_full(self) -> Self {
        self.with("span", -1)
    }

    /// Lets users close a section.
    pub fn collapsible(self) -> Self {
        self.with("collapsible", true)
    }

    /// Closes a section at first. Users can open it.
    pub fn collapsed(self) -> Self {
        self.collapsible().with("collapsed", true)
    }

    /// Puts the heading of a section next to its fields.
    pub fn aside(self) -> Self {
        self.with("aside", true)
    }

    /// Makes a section smaller.
    pub fn compact(self) -> Self {
        self.with("compact", true)
    }

    /// Shows the group only while a field has one of the values, or any with [`FILLED`].
    pub fn visible_when(mut self, field: &'static str, values: impl OneOf) -> Self {
        let values = values.values();
        self.visible.push(When {
            field,
            values,
            not: false,
        });
        self
    }

    /// Hides the group while a field has one of the values, or any with [`FILLED`].
    pub fn hidden_when(mut self, field: &'static str, values: impl OneOf) -> Self {
        let values = values.values();
        self.visible.push(When {
            field,
            values,
            not: true,
        });
        self
    }

    fn check(&self) -> Result<(), String> {
        let name = format!("{} {}", self.kind, self.heading);
        for (key, low) in [("columns", 1), ("span", -1)] {
            let n = self.set.get(key).and_then(Value::as_i64).unwrap_or(1);
            if !(low..=12).contains(&n) {
                return Err(format!("larakit: {name}: a form has from 1 to 12 columns"));
            }
        }
        let only = ["description", "collapsible", "aside", "compact"];
        if self.kind != "section" && only.iter().any(|k| self.set.contains_key(*k)) {
            return Err(format!(
                "larakit: {name}: only a section can have a description, close, be aside or compact"
            ));
        }
        Ok(())
    }
}

/// Where the fields of a form are.
pub(crate) enum Place {
    Field(&'static str),
    Group {
        kind: &'static str,
        heading: &'static str,
        set: Map<String, Value>,
        visible: Vec<When>,
        wrong: Result<(), String>,
        items: Vec<Place>,
    },
}

/// Gives the places, and puts the fields in order into `fields`.
pub(crate) fn layout<M>(items: Vec<Item<M>>, fields: &mut Vec<Field<M>>) -> Vec<Place> {
    items
        .into_iter()
        .map(|item| match item {
            Item::Field(f) => {
                let key = f.key;
                fields.push(*f);
                Place::Field(key)
            }
            Item::Group(g) => Place::Group {
                wrong: g.check(),
                kind: g.kind,
                heading: g.heading,
                set: g.set,
                visible: g.visible,
                items: layout(g.items, fields),
            },
        })
        .collect()
}

impl Place {
    pub fn define(list: &[Self]) -> Value {
        list.iter()
            .map(|place| match place {
                Self::Field(key) => json!({ "field": key }),
                Self::Group {
                    kind,
                    heading,
                    set,
                    visible,
                    items,
                    ..
                } => {
                    let mut v = set.clone();
                    v.insert("type".into(), json!(kind));
                    if !heading.is_empty() {
                        v.insert("heading".into(), json!(heading));
                    }
                    if !visible.is_empty() {
                        v.insert("visibleWhen".into(), When::define(visible));
                    }
                    v.insert("items".into(), Self::define(items));
                    Value::Object(v)
                }
            })
            .collect()
    }

    pub fn check(list: &[Self], keys: &[&str]) -> Result<(), String> {
        Self::check_in(list, keys, "")
    }

    fn check_in(list: &[Self], keys: &[&str], parent: &str) -> Result<(), String> {
        for place in list {
            let kind = match place {
                Self::Group { kind, .. } => *kind,
                Self::Field(_) => "field",
            };
            if (parent == "tabs") != (kind == "tab") {
                return Err("larakit: tabs hold tabs, and a tab is only in tabs".into());
            }
            if let Self::Group {
                heading,
                visible,
                wrong,
                items,
                ..
            } = place
            {
                wrong.clone()?;
                When::check(visible, heading, keys)?;
                Self::check_in(items, keys, kind)?;
            }
        }
        Ok(())
    }
}

/// Checks the fields of a form together.
pub(crate) fn check<M>(name: &str, fields: &[Field<M>], places: &[Place]) -> Result<(), String> {
    let keys: Vec<&str> = fields.iter().map(|f| f.key).collect();
    for (i, f) in fields.iter().enumerate() {
        if keys[..i].contains(&f.key) {
            return Err(format!("larakit: {name} has two fields named {}", f.key));
        }
        f.form.check(f.key, f.kind, f.start.is_some())?;
        for list in [&f.form.visible, &f.form.needed, &f.form.locked] {
            When::check(list, f.key, &keys)?;
        }
    }
    Place::check(places, &keys)
}

/// Puts the server's own values in place of what was sent for these fields. A field without a
/// value is as if nothing had been sent.
///
/// Keys that are no field of the form (`all`) are dropped, so nothing the form doesn't show
/// reaches the input.
pub(crate) fn guard(
    request: &mut Request,
    keys: Vec<&'static str>,
    values: Map<String, Value>,
    all: Vec<&'static str>,
) -> laravel::Result<()> {
    let json = request
        .header("content-type")
        .and_then(|t| t.split(';').next())
        .is_some_and(|t| {
            let t = t.trim().to_ascii_lowercase();
            t == "application/json" || t.ends_with("+json")
        });
    if !json {
        return Err(laravel::abort(415));
    }
    // An empty input is never transformed, so the values would be missing.
    let sent = request
        .content()
        .and_then(|b| serde_json::from_slice::<Map<String, Value>>(b).ok());
    let stranger = sent
        .as_ref()
        .is_some_and(|m| m.keys().any(|k| !all.contains(&k.as_str())));
    if keys.is_empty() && !stranger {
        return Ok(());
    }
    if sent.is_none_or(|m| m.is_empty()) {
        return Err(InvalidInput::new()
            .with("form", crate::words::say(request, "server.formEmpty"))
            .into());
    }
    request.transform_input(move |input| {
        input.retain(|k, _| all.contains(&k.as_str()));
        for key in &keys {
            match values.get(*key) {
                Some(v) => input.insert((*key).into(), v.clone()),
                None => input.remove(*key),
            };
        }
    });
    Ok(())
}

/// Edits a true or false value.
pub fn checkbox<M>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> bool + Send + Sync + 'static,
) -> Field<M> {
    field("checkbox", key, label, read)
}

/// Edits a true or false value with a switch.
pub fn toggle<M>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> bool + Send + Sync + 'static,
) -> Field<M> {
    field("toggle", key, label, read)
}

/// Lets users choose one of a few options that are all in sight.
pub fn radio<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    options: &[&str],
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    Field {
        roles: false,
        kind: "radio",
        ..select(key, label, options, read)
    }
}

/// Lets users choose one of a few options that look like buttons.
pub fn toggle_buttons<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    options: &[&str],
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    Field {
        roles: false,
        kind: "buttons",
        ..select(key, label, options, read)
    }
}

/// Lets users choose several options. The value is a list. For the records of a relationship, use
/// [`select_many`](crate::select_many) with [`Field::as_checkboxes`].
pub fn checkbox_list<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    options: &[&str],
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    Field {
        roles: false,
        kind: "checkboxes",
        ..select(key, label, options, read)
    }
    .multiple()
}

/// Edits a day, read and sent as `2026-01-31`: `|p: &Post| p.day.map(|d| d.to_string())`.
pub fn date_picker<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("date", key, label, read)
}

/// Edits a moment, read and sent as `2026-01-31T12:00:00Z`, and shown in the visitor's time zone.
pub fn date_time_picker<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("datetime", key, label, read)
}

/// Edits a time of day, read and sent as `12:00` or `12:00:30`.
pub fn time_picker<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("time", key, label, read)
}

/// Sends a value that nobody sees. A visitor can still change it, so the form's input must check it.
pub fn hidden_field<M, V: Into<Value>>(
    key: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("hidden", key, key, read)
}

macro_rules! looks {
    ($($(#[$doc:meta])* $name:ident($($arg:ident: $type:ty)?) $key:literal = $value:expr;)*) => {
        impl<M> Field<M> {
            $($(#[$doc])* pub fn $name(self $(, $arg: $type)?) -> Self { self.look($key, $value) })*
        }
    };
}

looks! {
    /// Marks the field. The form's input must still check it.
    required() "required" = true;
    /// Small text below the field.
    helper(text: &'static str) "helper" = text;
    /// Small text at the end of the label's line.
    hint(text: &'static str) "hint" = text;
    /// Hides the label, but not from screen readers.
    hidden_label() "hiddenLabel" = true;
    /// Puts the label in front of the field.
    inline_label() "inlineLabel" = true;
    /// Puts the label of a checkbox or toggle above it.
    label_above() "labelAbove" = true;
    /// Puts the cursor here when the form opens.
    autofocus() "autofocus" = true;
    /// Shows the text without letting users type. It is not a permission; [`Field::disabled`] is.
    read_only() "readOnly" = true;
    /// The right keyboard on a phone. The form's input must check the text.
    email() "input" = "email";
    /// The right keyboard on a phone. The form's input must check the text.
    tel() "input" = "tel";
    /// The right keyboard on a phone. The form's input must check the text.
    url() "input" = "url";
    /// The right keyboard on a phone.
    search() "input" = "search";
    /// Sends a number.
    numeric() "input" = "number";
    /// Adds a button that shows a password.
    revealable() "revealable" = true;
    /// Adds a button that copies the text.
    copyable() "copyable" = true;
    /// Text in front of what users type. It is not part of the value.
    prefix(text: &'static str) "prefix" = text;
    /// Text behind what users type. It is not part of the value.
    suffix(text: &'static str) "suffix" = text;
    /// Shapes what is typed: 9 is a digit, a is a letter, * is either, the rest is text.
    mask(pattern: &'static str) "mask" = pattern;
    /// Suggests texts.
    datalist(texts: &[&'static str]) "datalist" = json!(texts);
    /// The browser's, such as `email` or `off`.
    autocomplete(kind: &'static str) "autocomplete" = kind;
    /// The phone keyboard's, such as `words`.
    autocapitalize(kind: &'static str) "autocapitalize" = kind;
    /// The phone keyboard, such as `decimal`.
    input_mode(mode: &'static str) "inputMode" = mode;
    /// Limits a number, date or time in the browser. The form's input must still check it.
    min(value: impl Into<Value>) "min" = value;
    /// Limits a number, date or time in the browser. The form's input must still check it.
    max(value: impl Into<Value>) "max" = value;
    /// The step of a number.
    step(value: impl Into<Value>) "step" = value;
    /// Limits a text in the browser. The form's input must still check it.
    min_length(n: u32) "minLength" = n;
    /// Limits a text in the browser. The form's input must still check it.
    max_length(n: u32) "maxLength" = n;
    /// How tall a textarea is.
    rows(n: u8) "rows" = n;
    /// Lets a textarea grow with its text.
    autosize() "autosize" = true;
    /// Lets users choose the seconds of a time.
    seconds() "seconds" = true;
    /// Puts the options of a radio next to each other.
    inline() "inline" = true;
    /// Joins toggle buttons.
    grouped() "grouped" = true;
    /// Adds buttons to a checkbox list that choose all or none.
    select_all() "selectAll" = true;
    /// Spreads options over columns.
    columns(n: u8) "columns" = n;
    /// The color of a toggle that is on.
    on_color(color: &'static str) "onColor" = color;
    /// The color of a toggle that is off.
    off_color(color: &'static str) "offColor" = color;
    /// How many columns of the form the field takes.
    span(n: u8) "span" = n;
    /// Makes the field as wide as the form.
    span_full() "span" = -1;
}

impl<M> Field<M> {
    pub(crate) fn look(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.form.look.insert(key.into(), value.into());
        self
    }

    /// Reads the field as the form sends it.
    pub(crate) fn value(&self, m: &M) -> Value {
        let text = self.kind == "text" && self.form.input() != "number";
        match (self.read)(m) {
            Value::Null if text || self.kind == "textarea" || self.kind == "rich" => json!(""),
            v => v,
        }
    }

    /// Sets which formatting buttons appear in a [`rich_editor`](crate::rich_editor).
    pub fn toolbar(self, buttons: impl IntoIterator<Item = &'static str>) -> Self {
        let list: Vec<&'static str> = buttons.into_iter().collect();
        self.look("toolbar", json!(list))
    }

    /// Picks a hex color with a swatch and text input.
    pub fn color(self) -> Self {
        self.look("input", "color")
    }

    /// Sends a whole number.
    pub fn integer(self) -> Self {
        self.numeric().step(1)
    }

    /// Hides what is typed. The server never sends the value, so an empty one should mean
    /// "unchanged".
    pub fn password(self) -> Self {
        self.look("input", "password").autocomplete("new-password")
    }

    /// Colors chosen toggle buttons: value to gray, primary, info, success, warning or danger.
    pub fn colors<const N: usize>(self, colors: [(&'static str, &'static str); N]) -> Self {
        let colors: Map<String, Value> = colors
            .iter()
            .map(|(v, c)| ((*v).into(), json!(c)))
            .collect();
        self.look("colors", colors)
    }

    /// Shows the options of a select with several values as checkboxes.
    pub fn as_checkboxes(mut self) -> Self {
        self.kind = "checkboxes";
        self
    }

    /// Offers yes and no, as true and false, for a radio or buttons.
    pub fn yes_no(self, yes: &'static str, no: &'static str) -> Self {
        self.choices([Choice::new(true, yes), Choice::new(false, no)])
    }

    /// Shown while the field is empty.
    pub fn placeholder(mut self, text: &'static str) -> Self {
        if self.kind == "select" {
            self.choosing.placeholder = text;
            return self;
        }
        self.look("placeholder", text)
    }

    /// Shows the field only while another field has one of the values, or any with [`FILLED`].
    /// Several conditions must all be true. It runs in the browser and is not a permission.
    pub fn visible_when(mut self, field: &'static str, values: impl OneOf) -> Self {
        let values = values.values();
        self.form.visible.push(When {
            field,
            values,
            not: false,
        });
        self
    }

    /// Hides the field while another field has one of the values, or any with [`FILLED`].
    pub fn hidden_when(mut self, field: &'static str, values: impl OneOf) -> Self {
        let values = values.values();
        self.form.visible.push(When {
            field,
            values,
            not: true,
        });
        self
    }

    /// Marks the field as required while another field has one of the values, or any with
    /// [`FILLED`]. The form's input must still check it.
    pub fn required_when(mut self, field: &'static str, values: impl OneOf) -> Self {
        let values = values.values();
        self.form.needed.push(When {
            field,
            values,
            not: false,
        });
        self
    }

    /// Stops users from changing the field while another field has one of the values, or any with
    /// [`FILLED`]. It runs in the browser and is not a permission.
    pub fn disabled_when(mut self, field: &'static str, values: impl OneOf) -> Self {
        let values = values.values();
        self.form.locked.push(When {
            field,
            values,
            not: false,
        });
        self
    }

    /// Leaves the field out of the form. The server keeps its value.
    pub fn hidden(self) -> Self {
        self.hidden_on(FORMS)
    }

    /// Leaves the field out when the form is for [`CREATE`] or [`EDIT`]. The server keeps its value.
    pub fn hidden_on(mut self, forms: impl OneOf) -> Self {
        self.form.hidden = forms.values();
        self
    }

    /// Leaves the field out of every other form.
    pub fn visible_on(mut self, forms: impl OneOf) -> Self {
        let on = forms.values();
        self.form.hidden = FORMS.into_iter().filter(|f| !on.contains(f)).collect();
        self
    }

    /// Shows the field, but nobody can change it. The server keeps its value, whatever is sent.
    pub fn disabled(self) -> Self {
        self.disabled_on(FORMS)
    }

    /// [`Field::disabled`] when the form is for [`CREATE`] or [`EDIT`].
    pub fn disabled_on(mut self, forms: impl OneOf) -> Self {
        self.form.disabled = forms.values();
        self
    }

    /// Decides for each request who sees the field. Others can't read or change its value.
    pub fn allow_see(mut self, check: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Self {
        self.form.see = Some(Arc::new(check));
        self
    }

    /// Decides for each request who may change the field. For others it is disabled.
    pub fn allow_change(
        mut self,
        check: impl Fn(&Request) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.form.change = Some(Arc::new(check));
        self
    }
}

impl<M: Model> Resource<M> {
    /// How many fields of the form are next to each other. On a phone there is one.
    pub fn form_columns(mut self, n: u8) -> Self {
        self.form.insert("columns".into(), n.into());
        self
    }

    /// How wide the form is: `sm`, `md`, `lg`, `xl` or `full`.
    pub fn form_width(mut self, width: &'static str) -> Self {
        self.form.insert("width".into(), width.into());
        self
    }

    pub(crate) fn check_form(&self) -> Result<(), String> {
        let columns = self
            .form
            .get("columns")
            .and_then(Value::as_i64)
            .unwrap_or(1);
        if !(1..=12).contains(&columns) {
            return Err(format!(
                "larakit: {}: a form has from 1 to 12 columns",
                self.name
            ));
        }
        let width = self
            .form
            .get("width")
            .and_then(Value::as_str)
            .unwrap_or("md");
        if !["sm", "md", "lg", "xl", "full"].contains(&width) {
            return Err(format!(
                "larakit: {}: there is no form width {width}",
                self.name
            ));
        }
        check(self.name, &self.fields, &self.places)
    }

    pub(crate) fn define_form(&self) -> Value {
        let mut form = self.form.clone();
        form.insert("items".into(), Place::define(&self.places));
        Value::Object(form)
    }

    /// The fields that this visitor may not change in a form.
    pub(crate) fn guarded(&self, form: &str, request: &Request) -> Vec<&Field<M>> {
        self.fields
            .iter()
            .filter(|f| !f.form.open(form, request))
            .collect()
    }
}
