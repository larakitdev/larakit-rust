mod field;
mod guard;
mod layout;

use std::sync::Arc;

use laravel::http::Request;
use laravel::model::Model;
use serde_json::{Map, Value, json};

use crate::column::{BUTTON_SIZES, TOGGLE_VARIANTS, TONES};
use crate::resource::{Field, Resource};

pub use field::{
    checkbox, checkbox_list, code_editor, date_picker, date_time_picker, hidden_field, key_value,
    markdown_editor, one_time_code, radio, repeater, slider, tags_input, time_picker, toggle,
    toggle_buttons,
};
pub(crate) use guard::{clean_nul, guard, is_json, without_nul};
pub use layout::{Group, Item, callout, fieldset, grid, section, step, tab, tabs, wizard};
pub(crate) use layout::{GroupParts, Place, check, layout};

/// The form for a new record.
pub const CREATE: &str = "create";
/// The form for a record that is already there.
pub const EDIT: &str = "edit";
/// For conditions such as [`Field::visible_when`]: the other field has any value.
pub const FILLED: [&str; 0] = [];

pub(crate) const FORMS: [&str; 2] = [CREATE, EDIT];

/// Evaluated in the browser.
#[derive(Clone)]
pub(crate) struct When {
    pub(crate) field: &'static str,
    pub(crate) values: Vec<&'static str>,
    pub(crate) not: bool,
}

impl When {
    pub(crate) fn define(list: &[Self]) -> Value {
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

    pub(crate) fn check(list: &[Self], name: &str, keys: &[&str]) -> Result<(), String> {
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

pub(crate) type Allow = Arc<dyn Fn(&Request) -> bool + Send + Sync>;

/// How a field looks, and who may see and change it.
#[derive(Clone, Default)]
pub(crate) struct Form {
    pub(crate) visible: Vec<When>,
    pub(crate) needed: Vec<When>,
    pub(crate) locked: Vec<When>,
    pub(crate) hidden: Vec<&'static str>,
    pub(crate) disabled: Vec<&'static str>,
    pub(crate) look: Map<String, Value>,
    pub(crate) see: Option<Allow>,
    pub(crate) change: Option<Allow>,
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
        if has("autosize") && kind != "textarea" {
            return fail("only a textarea has autosize");
        }
        if has("rows") && !["textarea", "code"].contains(&kind) {
            return fail("only a textarea or code editor has rows");
        }
        if has("toolbar") && kind != "rich" {
            return fail("only a rich editor has a toolbar");
        }
        if (has("minHeight") || has("maxHeight")) && !["rich", "markdown"].contains(&kind) {
            return fail("only a rich or markdown editor has min or max height");
        }
        if let (Some(min), Some(max)) = (
            self.look.get("minHeight").and_then(Value::as_u64),
            self.look.get("maxHeight").and_then(Value::as_u64),
        ) && max > 0
            && min > max
        {
            return fail("minHeight cannot exceed maxHeight");
        }
        if has("fullWidth") && kind != "buttons" {
            return fail("only toggle buttons can be full width");
        }
        if let Some(color) = self.look.get("color").and_then(Value::as_str) {
            if !["tags", "slider"].contains(&kind) {
                return fail("only a tags input or slider has a tone color");
            }
            if !TONES.contains(&color) {
                return fail(&format!("there is no color {color}"));
            }
        }
        if (has("separator") || has("suggestions")) && kind != "tags" {
            return fail("only a tags input has separator or suggestions");
        }
        if (has("minItems") || has("maxItems")) && !["tags", "repeater"].contains(&kind) {
            return fail("only a tags input or repeater has minItems or maxItems");
        }
        if let (Some(min), Some(max)) = (
            self.look.get("minItems").and_then(Value::as_u64),
            self.look.get("maxItems").and_then(Value::as_u64),
        ) && max > 0
            && min > max
        {
            return fail("minItems cannot exceed maxItems");
        }
        if [
            "keyLabel",
            "valueLabel",
            "keyPlaceholder",
            "valuePlaceholder",
            "editableKeys",
            "editableValues",
        ]
        .iter()
        .any(|k| has(k))
            && kind != "keyvalue"
        {
            return fail("only a key-value field has key/value labels or editing options");
        }
        if (has("addLabel") || has("reorderable")) && !["keyvalue", "repeater"].contains(&kind) {
            return fail("only a key-value or repeater field has addLabel or reorderable");
        }
        if [
            "itemLabel",
            "collapsible",
            "collapsed",
            "cloneable",
            "table",
        ]
        .iter()
        .any(|k| has(k))
            && kind != "repeater"
        {
            return fail(
                "only a repeater has itemLabel, collapsible, collapsed, cloneable, table or subfields",
            );
        }
        if (has("range") || has("marks")) && kind != "slider" {
            return fail("only a slider has range or marks");
        }
        if (has("language") || has("wrap")) && kind != "code" {
            return fail("only a code editor has language or wrap");
        }
        if (has("length") || has("submitOnCompletion") || has("numeric")) && kind != "otp" {
            return fail("only a one-time code field has length, numeric or submitOnCompletion");
        }
        if kind == "otp"
            && let Some(len) = self.look.get("length").and_then(Value::as_u64)
            && !(2..=12).contains(&len)
        {
            return fail("one-time code length must be between 2 and 12");
        }
        if let Some(variant) = self.look.get("variant").and_then(Value::as_str) {
            if kind != "buttons" {
                return fail("only toggle buttons have a variant");
            }
            if !TOGGLE_VARIANTS.contains(&variant) {
                return fail(&format!("there is no toggle button variant {variant}"));
            }
        }
        if let Some(size) = self.look.get("size").and_then(Value::as_str) {
            if kind != "buttons" {
                return fail("only toggle buttons have a size");
            }
            if !BUTTON_SIZES.contains(&size) {
                return fail(&format!("there is no size {size}"));
            }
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

/// A list of fields and groups, for [`Resource::form`], [`section`], [`fieldset`] and [`grid`].
#[macro_export]
macro_rules! items {
    ($($item:expr),* $(,)?) => { vec![$($crate::Item::from($item)),*] };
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

    /// The fields with choices, and the repeaters, whose rows may have some.
    pub(crate) fn choosers(&self) -> Vec<&'static str> {
        let has = |f: &&Field<M>| crate::chosen::choices(f).is_some() || f.repeater.is_some();
        self.fields.iter().filter(has).map(|f| f.key).collect()
    }

    /// The fields that this visitor may not change in a form.
    pub(crate) fn guarded(&self, form: &str, request: &Request) -> Vec<&Field<M>> {
        self.fields
            .iter()
            .filter(|f| !f.form.open(form, request))
            .collect()
    }
}
