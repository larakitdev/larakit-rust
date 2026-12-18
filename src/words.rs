//! The panel's own texts in the visitor's language.

use std::collections::HashMap;
use std::sync::Arc;

use laravel::http::Request;

/// The texts of the visitor's language, kept in a request that went through the panel. Without
/// them the texts are English.
#[derive(Clone, Default)]
pub(crate) struct Words(pub(crate) Option<Arc<HashMap<String, String>>>);

impl Words {
    /// The text with this key, with each `{name}` of `vars` filled in.
    pub(crate) fn say(&self, key: &str, vars: &[(&str, String)]) -> String {
        let mut text = self
            .0
            .as_ref()
            .and_then(|m| m.get(key).cloned())
            .or_else(|| crate::locale::english(key))
            .unwrap_or_default();
        for (name, value) in vars {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }

    /// The label `text` in this language. One `made` from `key` is the text `labels.<key>` (such
    /// as `labels.published_at` or `labels.user.name`) when the application gave one, in a lang
    /// file or in `translations`, and the English `text` when it didn't. A label the application
    /// wrote itself is not looked up.
    pub(crate) fn label(&self, key: &str, text: &str, made: bool) -> String {
        if !made {
            return text.to_owned();
        }
        self.0
            .as_ref()
            .and_then(|m| m.get(&format!("labels.{key}")))
            .filter(|text| !text.is_empty())
            .map_or_else(|| text.to_owned(), Clone::clone)
    }

    /// One of the panel's own English texts in this language, and any other text as it is. A
    /// screen's own text is shown as it was given.
    pub(crate) fn word(&self, text: &str) -> String {
        if let Some(count) = text
            .strip_suffix(" deleted.")
            .filter(|n| n.parse::<u64>().is_ok())
        {
            return self.say("server.deletedCount", &[("count", count.to_string())]);
        }
        let key = match text {
            "Delete" => "table.delete",
            "Deleted." => "server.deleted",
            "View" => "table.view",
            "Create" => "form.create",
            "Update" => "server.update",
            "Save" => "form.save",
            "Yes" => "table.yes",
            "No" => "table.no",
            "Notifications" => "notifications.title",
            "Topbar" => "server.topbar",
            "Manage roles" => "server.manageRoles",
            "Roles" => "roles.title",
            "Delete this record? This can't be undone." => "server.deleteSure",
            "Delete the chosen records? This can't be undone." => "server.deleteManySure",
            _ => return text.to_string(),
        };
        self.say(key, &[])
    }
}

/// The texts of the visitor's language.
pub(crate) fn of(request: &Request) -> Words {
    request.extension::<Words>().cloned().unwrap_or_default()
}

/// The text with this key in the visitor's language.
pub(crate) fn say(request: &Request, key: &str) -> String {
    of(request).say(key, &[])
}

/// The text with this key, with each `{name}` of `vars` filled in.
pub(crate) fn say_with(request: &Request, key: &str, vars: &[(&str, String)]) -> String {
    of(request).say(key, vars)
}

/// One of the panel's own English texts in the visitor's language, and any other text as it is.
pub(crate) fn word(request: &Request, text: &str) -> String {
    of(request).word(text)
}
