//! Which fields of a form the input struct takes, read from its `Deserialize`.

use serde::de::{self, DeserializeOwned, Deserializer, Visitor};

use crate::resource::Field;

#[derive(Debug)]
struct Stop;

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stop")
    }
}

impl std::error::Error for Stop {}

impl de::Error for Stop {
    fn custom<T: std::fmt::Display>(_: T) -> Self {
        Stop
    }
}

/// A deserializer that reads nothing: it only notes the names a struct asks for.
struct Probe<'a>(&'a mut Option<&'static [&'static str]>);

impl<'de> Deserializer<'de> for Probe<'_> {
    type Error = Stop;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Stop> {
        Err(Stop)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Stop> {
        *self.0 = Some(fields);
        Err(Stop)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map enum identifier
        ignored_any
    }
}

/// The names of the fields of `In`, as its `Deserialize` reads them (after `rename` and
/// `rename_all`), or `None` when it is not a plain struct, such as one with a `flatten` field.
pub(crate) fn names<In: DeserializeOwned>() -> Option<&'static [&'static str]> {
    let mut out = None;
    let _ = In::deserialize(Probe(&mut out));
    out
}

/// Makes sure that the input takes every field of a form, so that nothing typed in one is
/// dropped without a word. A field that no form lets anyone change, and the roles, which are
/// kept with the roles, need no place in the input.
pub(crate) fn check<M>(
    place: &str,
    input: Option<(&'static str, &'static [&'static str])>,
    fields: &[Field<M>],
) -> Result<(), String> {
    let Some((name, names)) = input else {
        return Ok(());
    };
    for f in fields {
        if f.roles
            || crate::form::FORMS
                .iter()
                .all(|form| f.form.disabled.contains(form))
        {
            continue;
        }
        let key = f.key.split('.').next().unwrap_or(f.key);
        if !names.contains(&key) {
            return Err(format!(
                "larakit: {place}: {name} has no field for the form's field {:?} (add `{key}`, or `#[serde(rename = {key:?})]` on the field that takes it), so what is typed in it is never saved",
                f.key
            ));
        }
    }
    Ok(())
}

/// The input's short type name and field names, for [`check`].
pub(crate) fn of<In: DeserializeOwned>() -> Option<(&'static str, &'static [&'static str])> {
    let full = std::any::type_name::<In>();
    let short = full.rsplit("::").next().unwrap_or(full);
    names::<In>().map(|n| (short, n))
}
