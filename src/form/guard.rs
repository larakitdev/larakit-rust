use laravel::http::Request;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

/// Returns whether the request carries a JSON content type.
pub(crate) fn is_json(request: &Request) -> bool {
    request
        .header("content-type")
        .and_then(|t| t.split(';').next())
        .is_some_and(|t| {
            let t = t.trim().to_ascii_lowercase();
            t == "application/json" || t.ends_with("+json")
        })
}

/// Takes the NUL characters out of the texts of a value.
pub(crate) fn without_nul(value: &mut Value) {
    match value {
        Value::String(text) if text.contains('\0') => *text = text.replace('\0', ""),
        Value::Array(list) => list.iter_mut().for_each(without_nul),
        Value::Object(map) => map.values_mut().for_each(without_nul),
        _ => {}
    }
}

/// Takes the NUL characters out of the input the visitor sends. No text needs one, and PostgreSQL refuses it, which
/// would be an error of the server.
pub(crate) fn clean_nul(request: &mut Request) {
    request.transform_input(|input| input.values_mut().for_each(without_nul));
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
    if !is_json(request) {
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
