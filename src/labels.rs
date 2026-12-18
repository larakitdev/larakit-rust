//! Labels in place of paths in the errors of fields inside a list.

use std::sync::Arc;

use laravel::http::Request;
use laravel::validation::{InvalidInput, ValidatesRequest, ValidationError};
use serde::de::DeserializeOwned;

use crate::resource::Field;
use crate::words::Words;

/// The labels of a form's fields, with those of a repeater's subfields under it.
#[derive(Default)]
pub(crate) struct Labels(Vec<Label>);

struct Label {
    key: &'static str,
    text: &'static str,
    /// The text was made from the key, so the visitor's language may have its own.
    made: bool,
    inner: Labels,
}

/// Validates a form's input. An error of a field inside a list names it by its label, in the
/// visitor's language.
pub(crate) async fn validated<In>(request: &Request, labels: &Labels) -> laravel::Result<In>
where
    In: DeserializeOwned + ValidatesRequest + Send + 'static,
{
    let words = crate::words::of(request);
    let input = request
        .validate::<In>()
        .await
        .map_err(|e| label_nested(e, labels, &words))?;
    Ok(input)
}

/// The labels of `fields`, for [`validated`].
pub(crate) fn labels<M>(fields: &[Field<M>]) -> Arc<Labels> {
    Arc::new(tree(fields))
}

fn tree<M>(fields: &[Field<M>]) -> Labels {
    Labels(
        fields
            .iter()
            .map(|f| Label {
                key: f.key,
                text: f.label,
                made: f.made,
                inner: f.repeater.as_ref().map(|r| tree(r)).unwrap_or_default(),
            })
            .collect(),
    )
}

impl Labels {
    /// The label of the field at `path` when the path goes into a list, such as `items.1.sku` (a
    /// repeater's subfield) or `tags.0` (an item of a multiple select): the label of the last field
    /// the path names. `None` when the path holds no list position or names something that is
    /// not a field of the form.
    fn nested(&self, path: &str, words: &Words) -> Option<String> {
        let (mut fields, mut last, mut in_list) = (self, None, false);
        for part in path.split('.') {
            if part.parse::<u64>().is_ok() {
                in_list = true;
                continue;
            }
            let label = fields.0.iter().find(|label| label.key == part)?;
            (last, fields) = (Some(label), &label.inner);
        }
        last.filter(|_| in_list)
            .map(|label| words.label(label.key, label.text, label.made))
            .filter(|text| !text.is_empty())
    }
}

/// Puts the label of a field inside a list in its messages, where the validator wrote the field's
/// path: "The items.1.sku field is required." becomes "The SKU field is required.". The validator
/// names such a field by its path unless the input's rules give it a label, and then its messages
/// hold no path, so they stay as they are. Fields at the top keep their messages too: the
/// validator already words their names ("last name").
fn label_nested(error: ValidationError, labels: &Labels, words: &Words) -> ValidationError {
    let ValidationError::Invalid(invalid) = error else {
        return error;
    };
    if !invalid
        .errors()
        .keys()
        .any(|path| labels.nested(path, words).is_some())
    {
        return ValidationError::Invalid(invalid);
    }
    let mut out = InvalidInput::new();
    for (path, messages) in invalid.errors() {
        let label = labels.nested(path, words);
        for message in messages {
            out.add(
                path.clone(),
                label
                    .as_ref()
                    .map_or_else(|| message.clone(), |l| swap(message, path, l)),
            );
        }
    }
    if invalid.form() != "default" {
        out = out.for_form(invalid.form());
    }
    ValidationError::Invalid(out)
}

fn swap(message: &str, path: &str, label: &str) -> String {
    let pairs = [
        (path.to_owned(), label.to_owned()),
        (upper_first(path), upper_first(label)),
        (path.to_uppercase(), label.to_uppercase()),
    ];
    // One pass, as Go's strings.Replacer: the first pair that matches at a place wins.
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    'outer: while !rest.is_empty() {
        for (from, to) in &pairs {
            if let Some(after) = rest.strip_prefix(from.as_str()) {
                out.push_str(to);
                rest = after;
                continue 'outer;
            }
        }
        let c = rest.chars().next().expect("rest is not empty");
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn upper_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{repeater, select, text_input};

    fn form() -> Arc<Labels> {
        let nothing = |_: &()| Option::<String>::None;
        labels(&[
            text_input("title", "Title", nothing),
            select("tags", "Tags", &["go"], nothing),
            repeater(
                "items",
                "Items",
                [text_input("sku", "SKU", nothing)],
                nothing,
            ),
        ])
    }

    #[test]
    fn names_a_field_inside_a_list_by_its_label() {
        let errors = InvalidInput::new()
            .with("title", "The title field is required.")
            .with("items.1.sku", "The items.1.sku field is required.")
            .with("items.0.sku", "Items.0.sku must be short.")
            .with("tags.0", "The selected tags.0 is invalid.")
            .with("items.0.other", "The items.0.other field is required.");
        let ValidationError::Invalid(out) =
            label_nested(ValidationError::Invalid(errors), &form(), &Words::default())
        else {
            panic!("still invalid");
        };
        let e = out.errors();
        assert_eq!(e["title"], ["The title field is required."]);
        assert_eq!(e["items.1.sku"], ["The SKU field is required."]);
        assert_eq!(e["items.0.sku"], ["SKU must be short."]);
        assert_eq!(e["tags.0"], ["The selected Tags is invalid."]);
        assert_eq!(e["items.0.other"], ["The items.0.other field is required."]);
    }
}
