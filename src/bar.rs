use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use laravel::http::Request;
use laravel::time::Timestamp;
use laravel::validation::Validate;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::action::BoxFuture;
use crate::column::TONES;
use crate::permission::{Gate, allows, twice};
use crate::plugin::segment;
use crate::resource::looks;

/// The built-in icons. Part of the protocol. [`Panel::icon`](crate::Panel::icon) adds more.
pub const ICONS: &[&str] = &[
    "archive",
    "arrow-left",
    "arrow-right",
    "bell",
    "book",
    "briefcase",
    "calendar",
    "cart",
    "chart",
    "check",
    "clock",
    "code",
    "copy",
    "credit-card",
    "database",
    "download",
    "edit",
    "eye",
    "file",
    "filter",
    "flag",
    "folder",
    "gear",
    "globe",
    "heart",
    "help",
    "home",
    "image",
    "inbox",
    "key",
    "link",
    "list",
    "lock",
    "logout",
    "mail",
    "map-pin",
    "message",
    "moon",
    "package",
    "phone",
    "plus",
    "refresh",
    "search",
    "send",
    "shield",
    "star",
    "sun",
    "tag",
    "trash",
    "truck",
    "upload",
    "user",
    "users",
    "warning",
    "x",
];
const SHOWN: usize = 100;

/// The person who uses the panel.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Visitor {
    pub name: String,
    /// Shown below the name, such as an email address.
    pub detail: String,
    /// A picture's address. Without one, the initials are shown.
    pub avatar: String,
}

pub(crate) type SignOut = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<()>> + Send + Sync>;

pub(crate) type FindVisitor =
    Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<Option<Visitor>>> + Send + Sync>;

/// Shared styling and POST behavior for topbar links and hook buttons.
#[derive(Clone, Default)]
pub(crate) struct ButtonStyle {
    pub icon: &'static str,
    pub color: &'static str,
    pub variant: &'static str,
    pub size: &'static str,
    pub badge: &'static str,
    pub badge_color: &'static str,
    pub icon_only: bool,
    pub post: bool,
}

impl ButtonStyle {
    pub(crate) fn check(
        &self,
        kind: &str,
        name: &str,
        href: &str,
        icons: &Icons,
    ) -> Result<(), String> {
        if self.post && !href.starts_with('/') {
            return Err(format!(
                "larakit: the {kind} {name:?} can only post to a path on this site"
            ));
        }
        check_icon(icons, self.icon)?;
        looks(
            kind,
            name,
            self.color,
            self.variant,
            self.size,
            self.icon_only,
            self.icon,
        )?;
        check_tone(kind, name, "badge color", self.badge_color)
    }

    pub(crate) fn write_optional(&self, obj: &mut Value, include_icon_and_post: bool) {
        if include_icon_and_post && !self.icon.is_empty() {
            obj["icon"] = self.icon.into();
        }
        if !self.color.is_empty() {
            obj["color"] = self.color.into();
        }
        if !self.variant.is_empty() {
            obj["variant"] = self.variant.into();
        }
        if !self.size.is_empty() {
            obj["size"] = self.size.into();
        }
        if !self.badge.is_empty() {
            obj["badge"] = self.badge.into();
        }
        if !self.badge_color.is_empty() {
            obj["badgeColor"] = self.badge_color.into();
        }
        if self.icon_only {
            obj["iconOnly"] = true.into();
        }
        if include_icon_and_post && self.post {
            obj["post"] = true.into();
        }
    }
}

/// Validates an optional semantic color tone against the protocol palette.
pub(crate) fn check_tone(kind: &str, name: &str, role: &str, tone: &str) -> Result<(), String> {
    if !tone.is_empty() && !TONES.contains(&tone) {
        return Err(format!("larakit: {kind} {name:?} has no {role} {tone:?}"));
    }
    Ok(())
}

/// A button in the topbar or a line in the user menu.
#[derive(Clone)]
pub struct Link {
    label: &'static str,
    href: &'static str,
    style: ButtonStyle,
    allow: Arc<dyn Fn(&Request) -> bool + Send + Sync>,
}

impl Link {
    /// `href` is a path on this site, such as `/admin/posts`, or starts with `https://`. An address of the 0.4 panel
    /// such as `#/posts` still works: the panel sends it on to its page.
    pub fn new(label: &'static str, href: &'static str) -> Self {
        Self {
            label,
            href,
            style: ButtonStyle::default(),
            allow: Arc::new(|_| true),
        }
    }

    /// Sets the icon shown on the link button.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.style.icon = name;
        self
    }

    /// Sets the button color tone (for example `primary`, `success`, or `danger`).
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

    /// Displays a small badge next to the link label.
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

    /// Sends a POST request, such as for logging out. The address must be a path on this site.
    pub fn post(mut self) -> Self {
        self.style.post = true;
        self
    }

    /// Decides who sees the link. The default is everyone in the panel.
    pub fn allow(mut self, check: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Self {
        self.allow = Arc::new(check);
        self
    }

    pub(crate) fn check(&self, icons: &Icons) -> Result<(), String> {
        if self.label.is_empty() || !good_href(self.href) {
            return Err(format!(
                "larakit: the link {:?} needs a label, and an address that starts with / or https://",
                self.label
            ));
        }
        self.style.check("link", self.label, self.href, icons)
    }

    pub(crate) fn define(links: &[Self], request: &Request) -> Vec<Value> {
        links
            .iter()
            .filter(|l| (l.allow)(request))
            .map(|l| {
                let mut v = json!({
                    "label": l.label,
                    "href": l.href,
                    "icon": l.style.icon,
                    "post": l.style.post,
                });
                l.style.write_optional(&mut v, false);
                v
            })
            .collect()
    }
}

/// One line behind the bell.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Notification {
    pub id: String,
    pub title: String,
    pub body: String,
    pub icon: String,
    pub color: String,
    pub href: String,
    pub at: Timestamp,
    pub read: bool,
}

type List = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<Vec<Notification>>> + Send + Sync>;
type Read = Arc<dyn Fn(Request, Vec<String>, bool) -> BoxFuture<laravel::Result<()>> + Send + Sync>;

#[derive(Deserialize, Validate)]
struct Chosen {
    ids: Option<Vec<String>>,
    all: Option<bool>,
}

/// Puts a bell in the topbar. The application keeps the notifications.
#[derive(Clone)]
pub struct Notifications {
    list: List,
    read: Read,
    poll: u64,
    pub(crate) gate: Gate,
}

impl Notifications {
    /// `list` gives the visitor's notifications, newest first. At most 100 are shown.
    /// `read` marks the visitor's notifications as read: these, or all of them when the third
    /// argument is true. It must not touch what belongs to other people.
    pub fn new<L, R>(
        list: impl Fn(Request) -> L + Send + Sync + 'static,
        read: impl Fn(Request, Vec<String>, bool) -> R + Send + Sync + 'static,
    ) -> Self
    where
        L: Future<Output = laravel::Result<Vec<Notification>>> + Send + 'static,
        R: Future<Output = laravel::Result<()>> + Send + 'static,
    {
        Self {
            list: Arc::new(move |request| Box::pin(list(request))),
            read: Arc::new(move |request, ids, all| Box::pin(read(request, ids, all))),
            poll: 0,
            gate: None,
        }
    }

    /// Looks for new ones every so often. Without it, only when the panel opens.
    pub fn poll(mut self, every: Duration) -> Self {
        self.poll = every.as_secs().max(1);
        self
    }

    pub(crate) fn allowed(&self, request: &Request) -> bool {
        allows(&self.gate, request, "notifications")
    }

    pub(crate) fn define(&self) -> Value {
        json!({ "poll": self.poll })
    }

    pub(crate) async fn index(&self, request: Request) -> laravel::Result<Value> {
        if !self.allowed(&request) {
            return Err(laravel::abort(403));
        }
        let mut list = (self.list)(request).await?;
        list.truncate(SHOWN);
        for n in &mut list {
            if !good_href(&n.href) {
                n.href.clear();
            }
        }
        let unread = list.iter().filter(|n| !n.read).count();
        Ok(json!({ "data": list, "unread": unread }))
    }

    pub(crate) async fn mark(&self, request: Request) -> laravel::Result<Value> {
        if !self.allowed(&request) {
            return Err(laravel::abort(403));
        }
        let chosen = request.json::<Chosen>();
        let Ok(chosen) = chosen else {
            return Err(laravel::abort(422));
        };
        let ids = chosen.ids.unwrap_or_default();
        let all = chosen.all.unwrap_or_default();
        if all != ids.is_empty() || ids.len() > SHOWN {
            return Err(laravel::abort(422));
        }
        // The list is read again after marking, so it gets a request of its own.
        let (request, again) = twice(request);
        (self.read)(request, ids, all).await?;
        self.index(again).await
    }
}

pub(crate) type Icons = BTreeMap<&'static str, &'static str>;

pub(crate) fn check_icons(icons: &Icons) -> Result<(), String> {
    for (name, path) in icons {
        let good = |c: char| c.is_ascii_alphanumeric() || " ,.-".contains(c);
        if !segment(name) || path.is_empty() || !path.chars().all(good) {
            return Err(format!(
                "larakit: icon {name:?} needs a name of lowercase letters, digits and dashes, and an SVG path for a 24 by 24 drawing"
            ));
        }
    }
    Ok(())
}

pub(crate) fn check_icon(icons: &Icons, name: &str) -> Result<(), String> {
    if name.is_empty() || icons.contains_key(name) || ICONS.contains(&name) {
        return Ok(());
    }
    Err(format!(
        "larakit: unknown icon {name:?}: use a built-in one, or add it with Panel::icon"
    ))
}

/// A path on this site, not one of another host.
pub(crate) fn good_path(path: &str) -> bool {
    path.strip_prefix('/')
        .is_some_and(|rest| !rest.is_empty() && !rest.starts_with(['/', '\\']))
}

pub(crate) fn good_href(href: &str) -> bool {
    (href == "/" || good_path(href) || href.starts_with("#/") || href.starts_with("https://"))
        && !href.contains(|c: char| c.is_whitespace() || c == '\\')
}
