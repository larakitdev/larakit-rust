use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use laravel::http::Request;
use serde_json::Value;

use crate::resource::Field;

/// Keeps what the rich editor makes, the same as the browser does (ui/packages/react/src/kit/rich.tsx). Everything
/// else goes: scripts, styles, event handlers, and links that are not http, https, mailto, a
/// path or an anchor.
static RICH: LazyLock<ammonia::Builder<'static>> = LazyLock::new(|| {
    let mut b = ammonia::Builder::default();
    b.tags(HashSet::from([
        "p",
        "br",
        "strong",
        "b",
        "em",
        "i",
        "u",
        "s",
        "del",
        "h2",
        "h3",
        "h4",
        "ul",
        "ol",
        "li",
        "blockquote",
        "pre",
        "code",
        "a",
        "hr",
        "div",
        "span",
    ]))
    .generic_attributes(HashSet::new())
    .tag_attributes(HashMap::from([("a", HashSet::from(["href"]))]))
    .url_schemes(HashSet::from(["http", "https", "mailto"]))
    .url_relative(ammonia::UrlRelative::PassThrough)
    .link_rel(Some("noopener noreferrer"));
    b
});

/// Makes the HTML of a rich editor safe to show.
pub(crate) fn clean_rich(html: &str) -> String {
    RICH.clean(html).to_string()
}

/// The keys of the rich editors among `fields`.
pub(crate) fn rich_keys<M>(fields: &[Field<M>]) -> Arc<[&'static str]> {
    fields
        .iter()
        .filter(|f| f.kind == "rich")
        .map(|f| f.key)
        .collect()
}

/// Cleans the values of the rich editors before the request is validated, so what is saved is
/// safe even if it did not come from the panel.
pub(crate) fn clean_rich_input(request: &mut Request, keys: &Arc<[&'static str]>) {
    if keys.is_empty() {
        return;
    }
    let keys = keys.clone();
    request.transform_input(move |map| {
        for key in keys.iter() {
            if let Some(Value::String(s)) = map.get_mut(*key) {
                *s = clean_rich(s);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::clean_rich;

    #[test]
    fn cleans_rich_text() {
        let cases = [
            (
                r#"<p onclick="steal()">Hi <strong>there</strong></p><script>alert(1)</script><img src=x onerror=alert(1)>"#,
                "<p>Hi <strong>there</strong></p>",
            ),
            (
                r#"<a href="javascript:alert(1)">x</a>"#,
                "<a rel=\"noopener noreferrer\">x</a>",
            ),
            (
                r#"<a href="/orders/7">order</a>"#,
                r#"<a href="/orders/7" rel="noopener noreferrer">order</a>"#,
            ),
            (
                "<h2>Title</h2><ul><li>one</li></ul>",
                "<h2>Title</h2><ul><li>one</li></ul>",
            ),
            (r#"<iframe src="https://example.com"></iframe>ok"#, "ok"),
            (r#"<span style="color:red">red</span>"#, "<span>red</span>"),
        ];
        for (input, want) in cases {
            assert_eq!(clean_rich(input), want, "{input}");
        }
    }
}
