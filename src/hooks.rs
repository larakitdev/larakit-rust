//! Named UI render hooks and their declarative items.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use laravel::http::Request;
use serde_json::{Value, json};

use crate::action::{Action, check_panel_action, run_panel_action};
use crate::bar::{ButtonStyle, Icons, check_icon, check_tone, good_href};
use crate::permission::{Gate, allows};
use crate::plugin::{Installed, Manifest, Plugin};

/// The 24 canonical render hook slots supported by Larakit panels.
pub const HOOKS: &[&str] = &[
    "topbar.start",
    "topbar.before-search",
    "topbar.after-search",
    "topbar.end",
    "sidebar.header",
    "sidebar.nav.start",
    "sidebar.nav.end",
    "sidebar.footer",
    "content.start",
    "content.end",
    "page.header.actions.before",
    "page.header.actions.after",
    "table.toolbar.start",
    "table.toolbar.end",
    "table.before",
    "table.after",
    "form.before",
    "form.after",
    "infolist.before",
    "infolist.after",
    "body.start",
    "body.end",
    "auth.login.before",
    "auth.login.after",
];

/// The render hooks around the panel's own sign-in form. Guests see them, so they are on the sign-in page and not in
/// the definition of the panel.
pub(crate) const LOGIN_HOOKS: [&str; 2] = ["auth.login.before", "auth.login.after"];

type Allow = Arc<dyn Fn(&Request) -> bool + Send + Sync>;

/// Builder returned by [`HookItem::button`] supporting full button styling and `.badge(...)`.
#[derive(Clone)]
pub struct HookButton {
    label: &'static str,
    href: &'static str,
    style: ButtonStyle,
    allow: Allow,
}

impl HookButton {
    /// Sets the icon shown on the button.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.style.icon = name;
        self
    }

    /// Sets the semantic color tone (for example `primary`, `success`, or `danger`).
    pub fn color(mut self, tone: &'static str) -> Self {
        self.style.color = tone;
        self
    }

    /// Sets the button style variant: `solid`, `soft`, `outline`, `ghost`, or `link`.
    pub fn variant(mut self, variant: &'static str) -> Self {
        self.style.variant = variant;
        self
    }

    /// Uses the `solid` button variant.
    pub fn solid(self) -> Self {
        self.variant("solid")
    }

    /// Uses the `soft` button variant.
    pub fn soft(self) -> Self {
        self.variant("soft")
    }

    /// Uses the `outline` button variant.
    pub fn outline(self) -> Self {
        self.variant("outline")
    }

    /// Uses the `ghost` button variant.
    pub fn ghost(self) -> Self {
        self.variant("ghost")
    }

    /// Uses the `link` button variant.
    pub fn link(self) -> Self {
        self.variant("link")
    }

    /// Sets the button size: `xs`, `sm`, `md`, or `lg`.
    pub fn size(mut self, size: &'static str) -> Self {
        self.style.size = size;
        self
    }

    /// Displays a small badge next to the button label.
    pub fn badge(mut self, text: &'static str) -> Self {
        self.style.badge = text;
        self
    }

    /// Sets the badge color tone.
    pub fn badge_color(mut self, tone: &'static str) -> Self {
        self.style.badge_color = tone;
        self
    }

    /// Shows only the icon, using the label as its accessible tooltip.
    pub fn icon_only(mut self) -> Self {
        self.style.icon_only = true;
        self
    }

    /// Sends a POST request instead of navigating when clicked. The address must be a path on this site.
    pub fn post(mut self) -> Self {
        self.style.post = true;
        self
    }

    /// Decides per request whether the button is shown.
    pub fn allow(mut self, check: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Self {
        self.allow = Arc::new(check);
        self
    }
}

impl From<HookButton> for HookItem {
    fn from(button: HookButton) -> Self {
        Self {
            kind: HookKind::Button {
                label: button.label,
                href: button.href,
                style: button.style,
            },
            allow: button.allow,
            wrong: None,
        }
    }
}

#[derive(Clone)]
enum HookKind {
    Button {
        label: &'static str,
        href: &'static str,
        style: ButtonStyle,
    },
    Action(Arc<Action<()>>),
    Badge {
        label: &'static str,
        icon: &'static str,
        color: &'static str,
        href: &'static str,
    },
    Banner {
        title: &'static str,
        description: &'static str,
        icon: &'static str,
        color: &'static str,
    },
    Text {
        text: &'static str,
        icon: &'static str,
        color: &'static str,
    },
}

/// An item rendered inside a named [`Panel::render_hook`](crate::Panel::render_hook) slot.
#[derive(Clone)]
pub struct HookItem {
    kind: HookKind,
    allow: Allow,
    wrong: Option<&'static str>,
}

impl HookItem {
    fn from_kind(kind: HookKind) -> Self {
        Self {
            kind,
            allow: Arc::new(|_| true),
            wrong: None,
        }
    }

    /// Creates a link/button hook item pointing to `href`.
    pub fn button(label: &'static str, href: &'static str) -> HookButton {
        HookButton {
            label,
            href,
            style: ButtonStyle::default(),
            allow: Arc::new(|_| true),
        }
    }

    /// Creates an interactive server action hook item.
    pub fn action(action: Action<()>) -> Self {
        Self::from_kind(HookKind::Action(Arc::new(action)))
    }

    /// Creates a status badge hook item.
    pub fn badge(label: &'static str) -> Self {
        Self::from_kind(HookKind::Badge {
            label,
            icon: "",
            color: "",
            href: "",
        })
    }

    /// Creates an announcement or alert banner hook item.
    pub fn banner(title: &'static str) -> Self {
        Self::from_kind(HookKind::Banner {
            title,
            description: "",
            icon: "",
            color: "",
        })
    }

    /// Creates a compact inline text hook item.
    pub fn text(text: &'static str) -> Self {
        Self::from_kind(HookKind::Text {
            text,
            icon: "",
            color: "",
        })
    }

    /// Sets the icon for a badge, banner, or text hook item.
    pub fn icon(mut self, name: &'static str) -> Self {
        match &mut self.kind {
            HookKind::Button { style, .. } => style.icon = name,
            HookKind::Badge { icon, .. }
            | HookKind::Banner { icon, .. }
            | HookKind::Text { icon, .. } => *icon = name,
            HookKind::Action(_) => self.wrong = Some("configure icon on Action directly"),
        }
        self
    }

    /// Sets the semantic color tone for a badge, banner, or text hook item.
    pub fn color(mut self, tone: &'static str) -> Self {
        match &mut self.kind {
            HookKind::Button { style, .. } => style.color = tone,
            HookKind::Badge { color, .. }
            | HookKind::Banner { color, .. }
            | HookKind::Text { color, .. } => *color = tone,
            HookKind::Action(_) => self.wrong = Some("configure color on Action directly"),
        }
        self
    }

    /// Sets an optional link address on a badge item.
    pub fn href(mut self, href: &'static str) -> Self {
        match &mut self.kind {
            HookKind::Badge { href: target, .. } => *target = href,
            _ => self.wrong = Some("href is only supported on hook badges"),
        }
        self
    }

    /// Sets supporting description copy on a banner item.
    pub fn description(mut self, text: &'static str) -> Self {
        match &mut self.kind {
            HookKind::Banner { description, .. } => *description = text,
            _ => self.wrong = Some("description is only supported on hook banners"),
        }
        self
    }

    /// Decides per request whether the item is shown (and executable for action items).
    pub fn allow(mut self, check: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Self {
        self.allow = Arc::new(check);
        self
    }

    pub(crate) fn action_ref(&self) -> Option<&Action<()>> {
        match &self.kind {
            HookKind::Action(action) => Some(action),
            _ => None,
        }
    }

    pub(crate) fn is_button(&self) -> bool {
        matches!(self.kind, HookKind::Button { .. })
    }

    /// The name of its icon, empty without one. An action has its own.
    fn icon_name(&self) -> &'static str {
        match &self.kind {
            HookKind::Button { style, .. } => style.icon,
            HookKind::Badge { icon, .. }
            | HookKind::Banner { icon, .. }
            | HookKind::Text { icon, .. } => icon,
            HookKind::Action(_) => "",
        }
    }

    fn allowed(&self, gate: &Gate, request: &Request) -> bool {
        if !(self.allow)(request) {
            return false;
        }
        match &self.kind {
            HookKind::Action(action) => {
                allows(gate, request, &format!("hook.action.{}", action.name))
                    && action.allowed(request, &())
            }
            _ => true,
        }
    }

    fn check(&self, hook: &str, icons: &Icons, installed: &Installed) -> Result<(), String> {
        if let Some(problem) = self.wrong {
            return Err(format!("larakit: hook item: {problem}"));
        }
        match &self.kind {
            HookKind::Button { label, href, style } => {
                if label.is_empty() || !good_href(href) {
                    return Err(format!(
                        "larakit: hook button {label:?} needs a label, and an address that starts with / or https://"
                    ));
                }
                style.check("hook button", label, href, icons)
            }
            HookKind::Action(_) if LOGIN_HOOKS.contains(&hook) => Err(format!(
                "larakit: hook {hook:?} can't have an action, since nobody is signed in there"
            )),
            HookKind::Action(action) => check_panel_action("hook action", action, icons, installed),
            HookKind::Badge {
                label,
                icon,
                color,
                href,
            } => {
                if label.is_empty() {
                    return Err("larakit: hook badge needs a label".into());
                }
                if !href.is_empty() && !good_href(href) {
                    return Err(format!(
                        "larakit: hook badge {label:?} needs an address that starts with / or https://"
                    ));
                }
                check_icon(icons, icon)?;
                check_tone("hook badge", label, "color", color)
            }
            HookKind::Banner {
                title, icon, color, ..
            } => {
                if title.is_empty() {
                    return Err("larakit: hook banner needs a title".into());
                }
                check_icon(icons, icon)?;
                check_tone("hook banner", title, "color", color)
            }
            HookKind::Text { text, icon, color } => {
                if text.is_empty() {
                    return Err("larakit: hook text needs content".into());
                }
                check_icon(icons, icon)?;
                check_tone("hook text", text, "color", color)
            }
        }
    }

    fn define(&self, request: &Request) -> Value {
        match &self.kind {
            HookKind::Button { label, href, style } => {
                let mut v = json!({
                    "type": "button",
                    "label": label,
                    "href": href,
                });
                style.write_optional(&mut v, true);
                v
            }
            HookKind::Action(action) => json!({
                "type": "action",
                "action": action.define(request),
            }),
            HookKind::Badge {
                label,
                icon,
                color,
                href,
            } => {
                let mut v = json!({
                    "type": "badge",
                    "label": label,
                });
                write_str(&mut v, "icon", icon);
                write_str(&mut v, "color", color);
                write_str(&mut v, "href", href);
                v
            }
            HookKind::Banner {
                title,
                description,
                icon,
                color,
            } => {
                let mut v = json!({
                    "type": "banner",
                    "title": title,
                });
                write_str(&mut v, "description", description);
                write_str(&mut v, "icon", icon);
                write_str(&mut v, "color", color);
                v
            }
            HookKind::Text { text, icon, color } => {
                let mut v = json!({
                    "type": "text",
                    "text": text,
                });
                write_str(&mut v, "icon", icon);
                write_str(&mut v, "color", color);
                v
            }
        }
    }
}

fn write_str(obj: &mut Value, key: &str, value: &str) {
    if !value.is_empty() {
        obj[key] = value.into();
    }
}

/// Checks the panel's items, then each plugin's, whose errors name the plugin.
pub(crate) fn check_hooks(
    hooks: &BTreeMap<&'static str, Vec<HookItem>>,
    plugins: &[Plugin],
    icons: &Icons,
    installed: &Installed,
) -> Result<(), String> {
    let mut action_names = HashSet::new();
    check_hook_items(hooks, &mut action_names, icons, installed)?;
    for (plugin, manifest) in plugins.iter().zip(&installed.manifests) {
        check_hook_items(&plugin.hooks, &mut action_names, icons, installed).map_err(|e| {
            let problem = e.strip_prefix("larakit: ").unwrap_or(&e);
            format!("larakit: plugin {}: {problem}", manifest.id)
        })?;
    }
    Ok(())
}

fn check_hook_items(
    hooks: &BTreeMap<&'static str, Vec<HookItem>>,
    action_names: &mut HashSet<&'static str>,
    icons: &Icons,
    installed: &Installed,
) -> Result<(), String> {
    for (hook, items) in hooks {
        if !HOOKS.contains(hook) {
            return Err(format!("larakit: unknown render hook {hook:?}"));
        }
        for item in items {
            item.check(hook, icons, installed)?;
            if let Some(action) = item.action_ref()
                && !action_names.insert(action.name)
            {
                return Err(format!(
                    "larakit: render hooks have two actions named {:?}",
                    action.name
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn define_hooks(
    hooks: &BTreeMap<&'static str, Vec<HookItem>>,
    gate: &Gate,
    request: &Request,
) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for (hook, items) in hooks {
        if LOGIN_HOOKS.contains(hook) {
            continue;
        }
        let defined: Vec<Value> = items
            .iter()
            .filter(|item| item.allowed(gate, request))
            .map(|item| item.define(request))
            .collect();
        if !defined.is_empty() {
            out.insert((*hook).into(), Value::Array(defined));
        }
    }
    out
}

/// The items around the sign-in form that this guest may see, and those of the panel's own icons that they name.
pub(crate) fn define_guest_hooks(
    hooks: &BTreeMap<&'static str, Vec<HookItem>>,
    icons: &Icons,
    request: &Request,
) -> (
    serde_json::Map<String, Value>,
    serde_json::Map<String, Value>,
) {
    let (mut out, mut named) = (serde_json::Map::new(), serde_json::Map::new());
    for hook in LOGIN_HOOKS {
        let mut defined = Vec::new();
        // No item here is an action, so there is no permission to ask for.
        for item in hooks.get(hook).into_iter().flatten() {
            if !(item.allow)(request) {
                continue;
            }
            defined.push(item.define(request));
            if let Some((name, path)) = icons.get_key_value(item.icon_name()) {
                named.insert((*name).into(), (*path).into());
            }
        }
        if !defined.is_empty() {
            out.insert(hook.into(), Value::Array(defined));
        }
    }
    (out, named)
}

/// The plugins whose React draws around the sign-in form: their ids and which of the two hooks, and nothing else
/// about them.
pub(crate) fn guest_plugins(manifests: &[Manifest]) -> Value {
    manifests
        .iter()
        .filter_map(|m| {
            let hooks: Vec<&String> = m
                .hooks
                .iter()
                .filter(|hook| LOGIN_HOOKS.contains(&hook.as_str()))
                .collect();
            (!hooks.is_empty()).then(|| json!({ "id": m.id, "hooks": hooks }))
        })
        .collect()
}

pub(crate) async fn execute_hook_action(
    hooks: &BTreeMap<&'static str, Vec<HookItem>>,
    gate: &Gate,
    name: &str,
    request: Request,
) -> laravel::Result<laravel::http::Response> {
    let found = hooks.values().flatten().find_map(|item| {
        item.action_ref()
            .filter(|a| a.name == name)
            .map(|a| (item, a))
    });
    let (action, extra_allowed) = match found {
        Some((item, action)) => (Some(action), (item.allow)(&request)),
        None => (None, false),
    };
    run_panel_action(
        action,
        extra_allowed,
        gate,
        &format!("hook.action.{name}"),
        request,
    )
    .await
}
