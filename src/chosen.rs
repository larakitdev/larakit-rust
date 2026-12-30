//! Refuses the values of a select, radio, toggle buttons or checkbox list that are not among its choices.

use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;

use laravel::http::Request;
use laravel::validation::{InvalidInput, ValidationError};
use serde_json::{Map, Value};

use crate::choice::{Choice, Choosing};
use crate::form::is_json;
use crate::labels::{Label, Labels};
use crate::resource::Field;

/// What the server itself knows about a form's values, kept with the request while it is validated.
#[derive(Clone, Default)]
pub(crate) struct Known {
    /// The fields whose value the server put in, so nobody chose it.
    pub own: Vec<String>,
    /// The values that the record has, by the fields' keys. They may be sent back even when they are no longer among
    /// the choices.
    pub now: Arc<Map<String, Value>>,
}

impl Known {
    /// Takes what is known of a request that is about to be validated.
    pub(crate) fn put(self, request: &mut Request) {
        request.extensions_mut().insert(self);
    }
}

/// The values of the record's fields that have choices, and of its repeaters.
pub(crate) fn now<M>(fields: &[Field<M>], m: &M) -> Arc<Map<String, Value>> {
    let has = |f: &&Field<M>| choices(f).is_some() || f.repeater.is_some();
    Arc::new(
        fields
            .iter()
            .filter(has)
            .map(|f| (f.key.into(), f.value(m)))
            .collect(),
    )
}

/// The choices that the values of a field must be among, if they must.
pub(crate) fn choices<M>(f: &Field<M>) -> Option<Choosing> {
    let chooses = ["select", "radio", "checkboxes", "buttons"].contains(&f.kind)
        && !f.roles
        && !f.choosing.any_value;
    chooses.then(|| f.choosing.clone())
}

/// Lets a relation manager put in the parent's key, and gives the keys of `fields` that it wrote. Each one holds a
/// mark meanwhile, so a key is its own even when the visitor sent the same value.
pub(crate) fn attach(
    request: &mut Request,
    fields: Vec<&'static str>,
    attach: &(dyn Fn(&mut Request) + Send + Sync),
) -> Vec<String> {
    const MARK: &str = "\0larakit";
    let read = |request: &Request| request.parse::<Map<String, Value>>().unwrap_or_default();
    let sent = read(request);
    let keys = fields.clone();
    request.transform_input(move |input| {
        for key in &keys {
            input.insert((*key).into(), MARK.into());
        }
    });
    attach(request);
    let after = read(request);
    let own: Vec<String> = fields
        .iter()
        .filter(|key| after.get(**key).is_none_or(|v| v != MARK))
        .map(|key| (*key).to_owned())
        .collect();
    request.transform_input(move |input| {
        for key in &fields {
            if input.get(*key).is_some_and(|v| v == MARK) {
                match sent.get(*key) {
                    Some(v) => input.insert((*key).into(), v.clone()),
                    None => input.remove(*key),
                };
            }
        }
    });
    own
}

/// What was sent for a field, or for that field of a row.
struct Sent {
    path: String,
    values: Vec<String>,
    /// What was sent can't be a choice at all, such as a list for a single value.
    wrong: bool,
}

impl Sent {
    /// Nothing chosen has no values: whether that is allowed is up to the rules.
    fn read(path: String, value: Option<&Value>, choosing: &Choosing) -> Self {
        let value = value.unwrap_or(&Value::Null);
        let list = match entries(value) {
            Some(items) if choosing.multiple => items.into_iter().map(|(_, v)| v).collect(),
            _ => vec![value],
        };
        let wrong = list.iter().any(|v| v.is_array() || v.is_object());
        let values = list
            .into_iter()
            .filter(|v| !v.is_array() && !v.is_object())
            .flat_map(texts)
            .filter(|v| !v.is_empty())
            .collect();
        Self {
            path,
            values,
            wrong,
        }
    }
}

/// The items of a list with their places. The validator also reads an object whose keys are all places, such as
/// `{"0": "a"}`, as a list, so it is one here too.
fn entries(value: &Value) -> Option<Vec<(String, &Value)>> {
    match value {
        Value::Array(list) => Some(
            list.iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
        ),
        Value::Object(map) => {
            let mut list = map
                .iter()
                .map(|(key, v)| {
                    let place = key.parse::<usize>().ok()?;
                    (place.to_string() == *key).then_some((place, v))
                })
                .collect::<Option<Vec<_>>>()?;
            list.sort_by_key(|(place, _)| *place);
            Some(
                list.into_iter()
                    .map(|(place, v)| (place.to_string(), v))
                    .collect(),
            )
        }
        _ => None,
    }
}

/// The texts of a value, or of the items of a list.
fn texts(value: &Value) -> Vec<String> {
    match value {
        Value::Null => Vec::new(),
        Value::Array(list) => list.iter().map(text).collect(),
        v => vec![text(v)],
    }
}

fn text(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

/// The values that a page has, asked for once at most.
struct Now<F> {
    values: Arc<Map<String, Value>>,
    load: Option<F>,
}

impl<F: Future<Output = laravel::Result<Value>>> Now<F> {
    /// The values that a field, or with `row` that field of any row, has already.
    async fn of(&mut self, key: &str, row: Option<&str>) -> laravel::Result<Vec<String>> {
        if let Some(load) = self.load.take() {
            let Value::Object(all) = load.await? else {
                return Err(laravel::Error::msg(
                    "larakit: a page's form loads a value that is not an object",
                ));
            };
            self.values = Arc::new(all);
        }
        let value = self.values.get(key).unwrap_or(&Value::Null);
        let Some(row) = row else {
            return Ok(texts(value));
        };
        Ok(entries(value)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, r)| r.get(row))
            .flat_map(texts)
            .collect())
    }
}

/// The wrong fields of a request, by their paths. `load` gives the values that a page has, and is awaited only when a
/// value is not among the choices.
pub(crate) async fn wrong(
    request: &Request,
    fields: &Labels,
    load: Option<impl Future<Output = laravel::Result<Value>>>,
) -> laravel::Result<Vec<String>> {
    let chooses = |f: &Label| f.choices.is_some();
    if !fields
        .0
        .iter()
        .any(|f| chooses(f) || f.inner.0.iter().any(chooses))
    {
        return Ok(Vec::new());
    }
    // The validator reads nothing from a body that is not an object, and its rules say so.
    let body = match is_json(request) {
        true => request.json::<Value>()?,
        false => request.parse::<Value>()?,
    };
    let known = request.extension::<Known>().cloned().unwrap_or_default();
    let mut now = Now {
        values: known.now,
        load,
    };
    let mut paths = Vec::new();
    for f in &fields.0 {
        if known.own.iter().any(|key| key == f.key) {
            continue;
        }
        if let Some(choosing) = &f.choices {
            let sent = Sent::read(f.key.into(), body.get(f.key), choosing);
            paths.extend(refused(choosing, vec![sent], now.of(f.key, None)).await?);
        }
        // The values of all rows are asked for together, so a field has one query however many rows there are.
        let rows = body.get(f.key).and_then(entries).unwrap_or_default();
        for sub in &f.inner.0 {
            let Some(choosing) = &sub.choices else {
                continue;
            };
            let sent = rows
                .iter()
                .filter(|(_, row)| row.is_object())
                .map(|(place, row)| {
                    let path = format!("{}.{place}.{}", f.key, sub.key);
                    Sent::read(path, row.get(sub.key), choosing)
                })
                .collect();
            paths.extend(refused(choosing, sent, now.of(f.key, Some(sub.key))).await?);
        }
    }
    Ok(paths)
}

/// The paths among `sent` with a value that is neither a choice nor among those the field has now.
async fn refused(
    choosing: &Choosing,
    sent: Vec<Sent>,
    now: impl Future<Output = laravel::Result<Vec<String>>>,
) -> laravel::Result<Vec<String>> {
    let offered = |list: &[Choice]| -> Vec<String> {
        list.iter()
            .filter(|o| !o.disabled)
            .map(|o| text(&o.value))
            .collect()
    };
    let rest = |fine: &HashSet<String>| -> Vec<String> {
        let mut seen = HashSet::new();
        sent.iter()
            .flat_map(|s| &s.values)
            .filter(|v| !fine.contains(*v) && seen.insert(*v))
            .cloned()
            .collect()
    };
    let mut fine: HashSet<String> = offered(&choosing.options).into_iter().collect();
    if !rest(&fine).is_empty() {
        fine.extend(now.await?);
    }
    if let Some(remote) = &choosing.remote {
        let asked = rest(&fine);
        if !asked.is_empty() {
            fine.extend(offered(&(remote.find)(asked).await?));
        }
    }
    Ok(sent
        .into_iter()
        .filter(|s| s.wrong || s.values.iter().any(|v| !fine.contains(v)))
        .map(|s| s.path)
        .collect())
}

/// Puts the errors of the choices beside those of the input's rules. A field that the rules already refuse, or an item
/// of it, keeps their words.
pub(crate) fn beside(
    rules: Option<InvalidInput>,
    paths: Vec<String>,
    text: &str,
) -> Option<ValidationError> {
    let mut out = match rules {
        Some(rules) => rules,
        None if paths.is_empty() => return None,
        None => InvalidInput::new(),
    };
    for path in paths {
        let within = format!("{path}.");
        let had = out
            .errors()
            .keys()
            .any(|key| *key == path || key.starts_with(&within));
        if !had {
            out.add(path, text);
        }
    }
    Some(ValidationError::Invalid(out))
}
