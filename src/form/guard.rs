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

/// Puts the server's own values in place of what was sent for these fields. A field without a
/// value is as if nothing had been sent.
pub(crate) fn guard(
    request: &mut Request,
    keys: Vec<&'static str>,
    values: Map<String, Value>,
) -> laravel::Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    if !is_json(request) {
        return Err(laravel::abort(415));
    }
    // An empty input is never transformed, so the values would be missing.
    let sent = request
        .content()
        .and_then(|b| serde_json::from_slice::<Map<String, Value>>(b).ok());
    if sent.is_none_or(|m| m.is_empty()) {
        return Err(InvalidInput::new()
            .with("form", "The form is empty.")
            .into());
    }
    request.transform_input(move |input| {
        for key in &keys {
            match values.get(*key) {
                Some(v) => input.insert((*key).into(), v.clone()),
                None => input.remove(*key),
            };
        }
    });
    Ok(())
}
