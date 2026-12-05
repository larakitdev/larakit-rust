use serde::Serialize;

/// What a plugin's script can replace. Part of the protocol.
pub const PARTS: &[&str] = &[
    "nav",
    "topbar",
    "tenantSwitcher",
    "header",
    "breadcrumb",
    "table",
    "cell",
    "badge",
    "empty",
    "pagination",
    "filters",
    "form",
    "field",
    "button",
    "section",
    "tabs",
    "modal",
    "dashboard",
    "widget",
    "stat",
    "toast",
    "loading",
];

/// How a panel's pages are arranged. A plugin can go further and replace whole parts of the UI.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    /// `side` or `top`.
    pub nav: String,
    /// `on` or `off`. Without it, the user menu, the bell and the other buttons are at the
    /// bottom of the side menu.
    pub topbar: String,
    /// `full` or `narrow`.
    pub width: String,
    /// `dialog`, in the middle of the page, `drawer`, at its side, or `page`: each record has pages
    /// of its own to create, view and edit it, with addresses that can be shared.
    pub form: String,
    /// `fixed` or `collapsible`: a click on a heading of the side menu folds its group away, and
    /// the browser remembers it.
    pub groups: String,
    /// How many milliseconds to wait before showing a loading skeleton. Fast responses under this
    /// threshold show nothing. Defaults to `150`; set `0` to show skeletons immediately.
    pub loading_delay: u32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            nav: "side".into(),
            topbar: "on".into(),
            width: "full".into(),
            form: "dialog".into(),
            groups: "fixed".into(),
            loading_delay: 150,
        }
    }
}

impl Layout {
    pub(crate) fn check(&self) -> Result<(), String> {
        for (name, value, known) in [
            ("nav", &self.nav, &["side", "top"][..]),
            ("topbar", &self.topbar, &["on", "off"]),
            ("width", &self.width, &["full", "narrow"]),
            ("form", &self.form, &["dialog", "drawer", "page"]),
            ("groups", &self.groups, &["fixed", "collapsible"]),
        ] {
            if !known.contains(&value.as_str()) {
                return Err(format!("larakit: unknown layout {name} {value:?}"));
            }
        }
        if self.loading_delay > 10_000 {
            return Err(format!(
                "larakit: layout loading_delay {} must be at most 10000 ms",
                self.loading_delay
            ));
        }
        Ok(())
    }
}
