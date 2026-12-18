use std::sync::Arc;

use laravel::http::Request;
use serde_json::{Map, Value, json};

use super::{FORMS, OneOf, When};
use crate::choice::Choice;
use crate::resource::{Field, field, select};

/// Edits a true or false value.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`Checkbox`](crate::Checkbox).
pub fn checkbox<M>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> bool + Send + Sync + 'static,
) -> Field<M> {
    field("checkbox", key, label, read)
}

/// Edits a true or false value with a switch.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`Toggle`](crate::Toggle).
pub fn toggle<M>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> bool + Send + Sync + 'static,
) -> Field<M> {
    field("toggle", key, label, read)
}

/// Lets users choose one of a few options that are all in sight.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`Radio`](crate::Radio).
pub fn radio<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    options: &[&str],
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    Field {
        kind: "radio",
        ..select(key, label, options, read)
    }
}

/// Lets users choose one of a few options that look like buttons.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`ToggleButtons`](crate::ToggleButtons).
pub fn toggle_buttons<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    options: &[&str],
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    Field {
        kind: "buttons",
        ..select(key, label, options, read)
    }
}

/// Lets users choose several options. The value is a list. For the records of a relationship, use
/// [`SelectMany`](crate::SelectMany) with [`Field::as_checkboxes`].
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`CheckboxList`](crate::CheckboxList).
pub fn checkbox_list<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    options: &[&str],
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    Field {
        kind: "checkboxes",
        ..select(key, label, options, read)
    }
    .multiple()
}

/// Edits a day, read and sent as `2026-01-31`: `|p: &Post| p.day.map(|d| d.to_string())`.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`DatePicker`](crate::DatePicker).
pub fn date_picker<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("date", key, label, read)
}

/// Edits a moment, read and sent as `2026-01-31T12:00:00Z`, and shown in the visitor's time zone.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`DateTimePicker`](crate::DateTimePicker).
pub fn date_time_picker<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("datetime", key, label, read)
}

/// Edits a time of day, read and sent as `12:00` or `12:00:30`.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`TimePicker`](crate::TimePicker).
pub fn time_picker<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("time", key, label, read)
}

/// Sends a value that nobody sees. A visitor can still change it, so the form's input must check it.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`HiddenField`](crate::HiddenField).
pub fn hidden_field<M, V: Into<Value>>(
    key: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("hidden", key, key, read)
}

/// Edits a list of short text tags.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`TagsInput`](crate::TagsInput).
pub fn tags_input<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("tags", key, label, read)
}

/// Edits a map of string keys to string values.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`KeyValue`](crate::KeyValue).
pub fn key_value<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("keyvalue", key, label, read)
}

/// Edits a repeatable list of structured items, each with its own `fields`.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`Repeater`](crate::Repeater).
pub fn repeater<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    fields: impl IntoIterator<Item = Field<()>>,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    let mut made = field("repeater", key, label, read);
    made.repeater = Some(Arc::new(fields.into_iter().collect()));
    made
}

/// Edits a number or range along a track.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`Slider`](crate::Slider).
pub fn slider<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("slider", key, label, read)
}

/// Edits source code with an optional language mode.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`CodeEditor`](crate::CodeEditor).
pub fn code_editor<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("code", key, label, read)
}

/// Edits Markdown prose.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`MarkdownEditor`](crate::MarkdownEditor).
pub fn markdown_editor<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("markdown", key, label, read)
}

/// Edits a multi-digit verification code.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`OneTimeCode`](crate::OneTimeCode).
pub fn one_time_code<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("otp", key, label, read)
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
    /// Asks before an edit form saves a change to a checkbox list: it lists the options that were added
    /// and taken away, by group.
    confirm_changes() "confirmChanges" = true;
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
    /// Sets the color tone of tags or a slider.
    tone(color: &'static str) "color" = color;
    /// Stretches toggle buttons across the full width of the field.
    full_width() "fullWidth" = true;
    /// Minimum editor height in pixels for rich or markdown editors.
    min_height(px: u32) "minHeight" = px;
    /// Maximum editor height in pixels for rich or markdown editors.
    max_height(px: u32) "maxHeight" = px;
    /// Character that splits tags as the user types.
    separator(sep: &'static str) "separator" = sep;
    /// Minimum number of items for tags or repeater fields.
    min_items(n: usize) "minItems" = n;
    /// Heading for the key column in a key-value field.
    key_label(text: &'static str) "keyLabel" = text;
    /// Heading for the value column in a key-value field.
    value_label(text: &'static str) "valueLabel" = text;
    /// Placeholder for the key input in a key-value field.
    key_placeholder(text: &'static str) "keyPlaceholder" = text;
    /// Placeholder for the value input in a key-value field.
    value_placeholder(text: &'static str) "valuePlaceholder" = text;
    /// Label on the add button of a key-value or repeater field.
    add_label(text: &'static str) "addLabel" = text;
    /// Prevents editing keys in a key-value field.
    disable_editing_keys() "editableKeys" = false;
    /// Prevents editing values in a key-value field.
    disable_editing_values() "editableValues" = false;
    /// Lets users drag rows or items to reorder them.
    reorderable() "reorderable" = true;
    /// Label template for each item in a repeater.
    item_label(text: &'static str) "itemLabel" = text;
    /// Lets users collapse repeater items.
    collapsible() "collapsible" = true;
    /// Lets users duplicate repeater items.
    cloneable() "cloneable" = true;
    /// Displays repeater items in a compact table layout.
    table() "table" = true;
    /// Edits a two-thumb range on a slider.
    range() "range" = true;
    /// Shows tick marks along a slider.
    marks() "marks" = true;
    /// Syntax language for a code editor.
    language(lang: &'static str) "language" = lang;
    /// Wraps long lines in a code editor.
    wrap() "wrap" = true;
    /// Number of digits or characters in a one-time code field.
    length(n: u8) "length" = n;
    /// Submits the form automatically once the one-time code is filled.
    submit_on_completion() "submitOnCompletion" = true;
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
            Value::Null
                if text
                    || matches!(self.kind, "textarea" | "rich" | "code" | "markdown" | "otp") =>
            {
                json!("")
            }
            v => v,
        }
    }

    /// Sends a number, or restricts a one-time code field to digits.
    pub fn numeric(self) -> Self {
        if self.kind == "otp" {
            self.look("numeric", true)
        } else {
            self.look("input", "number")
        }
    }

    /// Suggests tags as the user types.
    pub fn suggestions(self, tags: impl IntoIterator<Item = &'static str>) -> Self {
        let list: Vec<&'static str> = tags.into_iter().collect();
        self.look("suggestions", json!(list))
    }

    /// Starts repeater items collapsed. Users can open them.
    pub fn collapsed(self) -> Self {
        self.collapsible().look("collapsed", true)
    }

    /// Sets which formatting buttons appear in a [`RichEditor`](crate::RichEditor).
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

    /// Colors chosen toggle buttons: gray, primary, info, success, warning, danger, indigo, purple, rose, orange, teal or cyan.
    pub fn colors<const N: usize>(self, colors: [(&'static str, &'static str); N]) -> Self {
        let colors: Map<String, Value> = colors
            .iter()
            .map(|(v, c)| ((*v).into(), json!(c)))
            .collect();
        self.look("colors", colors)
    }

    /// Sets how toggle buttons look when chosen: `solid`, `soft` or `outline`.
    pub fn variant(self, style: &'static str) -> Self {
        self.look("variant", style)
    }

    pub fn solid(self) -> Self {
        self.variant("solid")
    }

    pub fn soft(self) -> Self {
        self.variant("soft")
    }

    pub fn outline(self) -> Self {
        self.variant("outline")
    }

    /// Sets how large toggle buttons are: `xs`, `sm`, `md` or `lg`.
    pub fn size(self, size: &'static str) -> Self {
        self.look("size", size)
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

    /// Shows the field only while another field has one of the values, or any with [`FILLED`](super::FILLED).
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

    /// Hides the field while another field has one of the values, or any with [`FILLED`](super::FILLED).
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
    /// [`FILLED`](super::FILLED). The form's input must still check it.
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
    /// [`FILLED`](super::FILLED). It runs in the browser and is not a permission.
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

    /// Leaves the field out when the form is for [`CREATE`](super::CREATE) or [`EDIT`](super::EDIT). The server keeps its value.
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

    /// [`Field::disabled`] when the form is for [`CREATE`](super::CREATE) or [`EDIT`](super::EDIT).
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
