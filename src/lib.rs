//! Admin panels for Laravel for Rust.
pub mod action;
mod ask;
mod bar;
mod choice;
mod column;
mod dashboard;
mod dates;
mod filter;
mod form;
mod layout;
mod locale;
mod packed;
mod page;
mod permission;
mod plugin;
mod resource;
mod rich;
mod roles;
mod rolescreen;
mod rolesfield;
mod theme;
mod words;

use std::collections::HashMap;
use std::sync::Arc;

use bar::FindVisitor;
pub use bar::{ICONS, Link, Notification, Notifications, Visitor};
pub use choice::{Choice, nothing, select, select_from, select_many, select_search};
pub use dashboard::{
    Point, Series, Stat, Widget, bar_chart, bar_series, column_chart, column_series, custom_widget,
    doughnut_chart, line_chart, line_series, list, stats,
};
pub use dates::{DateRange, dates};
pub use filter::{
    Filter, custom_filter, date_filter, select_filter, select_filter_from, toggle_filter,
    yes_no_filter,
};
pub use form::{
    CREATE, EDIT, FILLED, Group, Item, OneOf, checkbox, checkbox_list, date_picker,
    date_time_picker, fieldset, grid, hidden_field, radio, section, tab, tabs, time_picker, toggle,
    toggle_buttons,
};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel::http::{IntoResponse, Json, Middleware, Next, Request, Response};
use laravel::routing::Params;
use laravel::view::Html;
pub use layout::{Layout, PARTS};
pub use locale::LOCALES;
pub use page::Page;
pub use permission::{Permission, user_id};
use plugin::{Installed, segment};
pub use plugin::{Plugin, Preset};
pub use resource::{
    Button, Column, Field, Resource, Screen, badge, boolean, color, contains, custom, custom_field,
    file_upload, image, record, rich_editor, text, text_input, textarea,
};
pub use roles::{Role, Roles, delete_role, give_role, roles_of, save_role, take_role};
pub use rolesfield::roles_field;
use serde_json::json;
pub use theme::{PRESETS, TOKENS, Theme, Tokens};

type Access = Arc<dyn Fn(&Request) -> bool + Send + Sync>;

/// A service provider that serves an admin panel.
pub struct Panel {
    name: String,
    path: String,
    access: Access,
    theme: Theme,
    layout: Layout,
    screens: Vec<Arc<dyn Screen>>,
    dashboard: Vec<Widget>,
    pages: Vec<Page>,
    dates: u32,
    plugins: Vec<Plugin>,
    user: Option<FindVisitor>,
    user_menu: Vec<Link>,
    links: Vec<Link>,
    notifications: Option<Notifications>,
    logo: &'static str,
    logo_dark: &'static str,
    favicon: &'static str,
    icons: bar::Icons,
    can: permission::Gate,
    roles: Option<Roles>,
    login: Option<String>,
    logout: Option<bar::SignOut>,
    csp: String,
    locale: locale::LocaleConfig,
}

#[derive(Clone)]
struct Guard {
    access: Access,
    roles: Option<Roles>,
    screen: Option<Arc<rolescreen::Screen>>,
    login: Option<Arc<str>>,
    /// The panel's own path, and its API's.
    page: Arc<str>,
    api: Arc<str>,
    csp: Arc<str>,
    locale: locale::LocaleConfig,
}

/// The policy of the panel's page: only its own scripts, and nothing may frame it.
pub const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; font-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

impl Middleware for Guard {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let mut request = permission::log_in(request).await;
        let (_, _, _, messages) = self.locale.resolve(Some(&request));
        request
            .extensions_mut()
            .insert(words::Words(Some(Arc::new(messages))));
        let (api, page) = (
            request.path().starts_with(&*self.api),
            // The router takes "/admin/" for "/admin", so the page keeps its policy there too.
            request.path().trim_end_matches('/') == &*self.page,
        );
        if !(self.access)(&request) {
            return match &self.login {
                // The UI keeps an open form and says where to sign in again.
                Some(login) if api => Ok(Json(
                    json!({ "message": words::say(&request, "page.signedOut"), "login": &**login }),
                )
                .into_response()
                .with_status(401)),
                Some(login) => Ok(laravel::http::Redirect::to(&**login).into_response()),
                None => Err(laravel::abort(403)),
            };
        }
        let request = match &self.roles {
            Some(roles) => roles.grant(request, self.screen.clone()).await,
            None => request,
        };
        let previewing = request
            .extension::<roles::Granted>()
            .is_some_and(|g| g.preview.is_some());
        if previewing && api && !matches!(request.method().as_str(), "GET" | "HEAD") {
            return Ok(
                Json(json!({ "message": words::say(&request, "roles.previewOnly") }))
                    .into_response()
                    .with_status(403),
            );
        }
        let mut response = next.run(request).await;
        let headers = response.headers_mut();
        let mut set = |name: &'static str, value: &str| {
            if let Ok(value) = value.parse() {
                headers.entry(name).or_insert(value);
            }
        };
        set("x-content-type-options", "nosniff");
        set("referrer-policy", "same-origin");
        set("x-frame-options", "DENY");
        if page && !self.csp.is_empty() {
            set("content-security-policy", &self.csp);
        }
        if api {
            // What an admin saw is not kept on a shared computer.
            set("cache-control", "no-store");
        }
        Ok(response)
    }
}

impl Panel {
    /// `access` decides who may enter, so a panel is never open by accident.
    pub fn new(
        name: impl Into<String>,
        path: impl Into<String>,
        access: impl Fn(&Request) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            path: path.into(),
            access: Arc::new(access),
            theme: Theme::default(),
            layout: Layout::default(),
            screens: Vec::new(),
            dashboard: Vec::new(),
            pages: Vec::new(),
            dates: 0,
            plugins: Vec::new(),
            user: None,
            user_menu: Vec::new(),
            links: Vec::new(),
            notifications: None,
            logo: "",
            logo_dark: "",
            favicon: "",
            icons: bar::Icons::new(),
            can: None,
            roles: None,
            login: None,
            logout: None,
            csp: CSP.into(),
            locale: locale::LocaleConfig::default(),
        }
    }

    /// Picks one of the 64 built-in languages (see [`LOCALES`]) or a custom locale defined via
    /// [`Panel::lang_dir`] or [`Panel::translations`]. Defaults to `"en"`.
    pub fn locale(mut self, code: impl Into<String>) -> Self {
        self.locale.locale = code.into();
        self
    }

    /// Chooses the language per request (for example from the user or session).
    pub fn locale_by(
        mut self,
        choose: impl Fn(&Request) -> String + Send + Sync + 'static,
    ) -> Self {
        self.locale.locale_by = Some(Arc::new(choose));
        self
    }

    /// Sets the directory holding `<locale>.json` override or custom language files.
    /// By default Larakit checks `lang/vendor/larakit` (and `lang/larakit`) if present.
    pub fn lang_dir(mut self, dir: impl Into<String>) -> Self {
        self.locale.lang_dir = Some(dir.into());
        self
    }

    /// Disables automatic filesystem lookups in `lang/vendor/larakit`.
    pub fn no_lang_dir(mut self) -> Self {
        self.locale.lang_dir = Some("-".into());
        self
    }

    /// Overrides individual UI strings (or defines custom locales) for `locale`.
    pub fn translations<K, V, I>(mut self, locale: impl Into<String>, entries: I) -> Self
    where
        K: Into<String>,
        V: Into<String>,
        I: IntoIterator<Item = (K, V)>,
    {
        self.locale.translations.insert(
            locale.into(),
            entries
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        );
        self
    }

    /// Returns per-request translation overrides for the resolved locale.
    pub fn translations_by(
        mut self,
        f: impl Fn(&Request, &str) -> HashMap<String, String> + Send + Sync + 'static,
    ) -> Self {
        self.locale.translations_by = Some(Arc::new(f));
        self
    }

    /// Replaces the Content-Security-Policy of the panel's page, which is [`CSP`]. An empty
    /// one sends none. Widen it, such as for images of another site, rather than drop it.
    pub fn csp(mut self, policy: impl Into<String>) -> Self {
        self.csp = policy.into();
        self
    }

    /// Where people sign in, such as `/login`. A visitor that `access` refuses is sent
    /// there from the panel, and the panel's requests answer 401, so that the UI keeps
    /// an open form and asks them to sign in again in another tab.
    pub fn login(mut self, path: impl Into<String>) -> Self {
        self.login = Some(path.into());
        self
    }

    /// Decides permissions by name, such as `posts.update` or `widget.overview`. It comes
    /// before the rules in code: both must agree. Without it, every permission is given.
    /// [`Panel::permissions`] lists the names.
    pub fn can(mut self, check: impl Fn(&Request, &str) -> bool + Send + Sync + 'static) -> Self {
        self.can = Some(Arc::new(check));
        self
    }

    /// Keeps roles and their permissions in the database, in place of [`Panel::can`].
    /// Their tables come with them, in the application's migrations.
    pub fn roles(mut self, roles: Roles) -> Self {
        self.roles = Some(roles);
        self
    }

    /// Every permission of the panel, in the order of the menu. They come from the screens,
    /// pages and widgets, so they always match the code.
    pub fn permissions(&self) -> Vec<Permission> {
        let mut list: Vec<Permission> = self
            .all_screens()
            .iter()
            .flat_map(|s| s.permissions())
            .collect();
        list.extend(self.pages.iter().flat_map(Page::permissions));
        let installed = Installed::new(&self.plugins).map(|i| i.manifests);
        let ids = installed.unwrap_or_default();
        for (plugin, manifest) in self.plugins.iter().zip(&ids) {
            for page in &plugin.pages {
                let name = format!("page.{}/{}", manifest.id, page.name);
                list.push(Permission::new(name, page.label, "Pages"));
            }
        }
        for w in self.all_widgets() {
            list.push(Permission::new(
                format!("widget.{}", w.name),
                w.label,
                "Dashboard",
            ));
        }
        if self.notifications.is_some() {
            list.push(Permission::new("notifications", "Notifications", "Topbar"));
        }
        if self.roles.as_ref().is_some_and(|r| r.screen) {
            list.push(Permission::new(rolescreen::ROLES, "Manage roles", "Roles"));
        }
        list
    }

    /// Says who is using the panel. With it, the topbar has a user menu. `None` hides the menu.
    pub fn user<F>(mut self, find: impl Fn(Request) -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = laravel::Result<Option<Visitor>>> + Send + 'static,
    {
        self.user = Some(Arc::new(move |request| Box::pin(find(request))));
        self
    }

    /// Puts "Log out" at the end of the user menu, for people who sign in as `U`. They sign out
    /// with a POST to the panel's path and `/logout`, and go to [`Panel::login`], or to `/`.
    pub fn logout<U: laravel::auth::Authenticatable>(mut self) -> Self {
        self.logout = Some(Arc::new(|request: Request| {
            Box::pin(async move {
                let (parts, _) = request.into_http().into_parts();
                laravel::auth::Auth::<U>::of(&parts).await?.logout().await
            })
        }));
        self
    }

    /// Adds lines to the user menu, such as a profile.
    pub fn user_menu(mut self, links: impl IntoIterator<Item = Link>) -> Self {
        self.user_menu = links.into_iter().collect();
        self
    }

    /// Puts buttons in the topbar.
    pub fn links(mut self, links: impl IntoIterator<Item = Link>) -> Self {
        self.links = links.into_iter().collect();
        self
    }

    /// Puts a bell in the topbar.
    pub fn notifications(mut self, notifications: Notifications) -> Self {
        self.notifications = Some(notifications);
        self
    }

    /// A picture in place of the name, such as `/img/logo.svg`.
    pub fn logo(mut self, path: &'static str) -> Self {
        self.logo = path;
        self
    }

    /// The logo for dark mode.
    pub fn logo_dark(mut self, path: &'static str) -> Self {
        self.logo_dark = path;
        self
    }

    /// The picture in the browser's tab.
    pub fn favicon(mut self, path: &'static str) -> Self {
        self.favicon = path;
        self
    }

    /// Adds an icon: a name and the path of an SVG line drawing, 24 by 24.
    pub fn icon(mut self, name: &'static str, path: &'static str) -> Self {
        self.icons.insert(name, path);
        self
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = theme;
        self
    }

    /// Sets how pages are arranged.
    pub fn layout(mut self, layout: Layout) -> Self {
        self.layout = layout;
        self
    }

    /// Sets the first page. Without widgets, the first screen is.
    pub fn dashboard(mut self, widgets: impl IntoIterator<Item = Widget>) -> Self {
        self.dashboard = widgets.into_iter().collect();
        self
    }

    /// Adds a page of its own to the menu, after the screens: a heading, buttons and widgets.
    pub fn page(mut self, page: Page) -> Self {
        self.pages.push(page);
        self
    }

    /// Puts a date filter on the dashboard, which starts with this many last days. Widgets read
    /// the choice with [`dates()`].
    pub fn dates(mut self, days: u32) -> Self {
        self.dates = days;
        self
    }

    /// Adds a plugin: screens, widgets, looks and components.
    pub fn plugin(mut self, plugin: Plugin) -> Self {
        self.plugins.push(plugin);
        self
    }

    pub fn screen(mut self, screen: impl Screen) -> Self {
        self.screens.push(Arc::new(screen));
        self
    }

    /// Checks the panel. Registering a panel that fails this check stops the application.
    pub fn check(&self) -> Result<(), String> {
        if !self
            .path
            .strip_prefix('/')
            .is_some_and(|p| p.split('/').all(segment))
        {
            return Err(format!("larakit: invalid panel path {:?}", self.path));
        }
        let installed = Installed::new(&self.plugins)?;
        self.theme.resolve(&installed.presets)?;
        self.layout.check()?;
        self.locale.check()?;
        if self.dates > 366 {
            return Err("larakit: the date filter can start with up to 366 days".into());
        }
        if self.roles.is_some() && self.can.is_some() {
            return Err("larakit: a panel takes roles or can, not both".into());
        }
        if let Some(roles) = self.roles.as_ref().filter(|r| r.screen) {
            roles.people.check()?;
        }
        bar::check_icons(&self.icons)?;
        for link in self.links.iter().chain(&self.user_menu) {
            link.check(&self.icons)?;
        }
        for path in [self.logo, self.logo_dark, self.favicon] {
            if !path.is_empty() && !bar::good_path(path) {
                return Err(format!(
                    "larakit: {path:?} must be a path on this site, such as /img/logo.svg"
                ));
            }
        }
        for page in self.plugins.iter().flat_map(|p| &p.pages) {
            bar::check_icon(&self.icons, page.icon)?;
        }
        let mut widgets = Vec::new();
        for widget in &self.all_widgets() {
            if !segment(widget.name) || widgets.contains(&widget.name) {
                return Err(format!(
                    "larakit: widget name {:?} is invalid or used twice",
                    widget.name
                ));
            }
            widgets.push(widget.name);
            widget.check(&installed)?;
        }
        // "page" and "widget" start the permissions of pages and widgets, so a screen named so
        // could share one.
        let mut seen = vec![
            "panel",
            "dashboard",
            "plugins",
            "notifications",
            "page",
            "widget",
        ];
        if self.roles.as_ref().is_some_and(|r| r.screen) {
            seen.push("roles");
        }
        for screen in &self.all_screens() {
            if !segment(screen.name()) || seen.contains(&screen.name()) {
                return Err(format!(
                    "larakit: resource name {:?} is invalid, reserved or used twice",
                    screen.name()
                ));
            }
            seen.push(screen.name());
            screen.check()?;
            if screen.roles_field() && !self.roles.as_ref().is_some_and(|r| r.screen) {
                return Err(format!(
                    "larakit: {}: the roles field needs roles with a screen",
                    screen.name()
                ));
            }
            for icon in screen.icons() {
                bar::check_icon(&self.icons, icon)?;
            }
            for (place, kind) in screen.types() {
                installed.check(place, kind)?;
            }
        }
        for page in &self.pages {
            if !segment(page.name) || seen.contains(&page.name) {
                return Err(format!(
                    "larakit: page name {:?} is invalid, or a screen or page has it",
                    page.name
                ));
            }
            seen.push(page.name);
            page.check(&installed)?;
            for icon in page.icons() {
                bar::check_icon(&self.icons, icon)?;
            }
        }
        Ok(())
    }

    fn all_widgets(&self) -> Vec<Widget> {
        let more = self.plugins.iter().flat_map(|p| &p.widgets);
        self.dashboard.iter().chain(more).cloned().collect()
    }

    fn all_screens(&self) -> Vec<Arc<dyn Screen>> {
        let more = self.plugins.iter().flat_map(|p| &p.screens);
        self.screens.iter().chain(more).cloned().collect()
    }
}

/// The path of a file, with an id that changes when the file does. The host is left
/// out, so it can't be wrong behind a proxy.
fn asset(namespace: &str, name: &str) -> String {
    let url = laravel::url::vendor_asset(namespace, name);
    url.find("/vendor/")
        .map_or(url.clone(), |at| url[at..].to_owned())
}

/// Finds records of every screen that may be searched, for the box at the top.
async fn search(
    screens: &[Arc<dyn Screen>],
    request: &Request,
) -> laravel::Result<serde_json::Value> {
    let text = resource::all(request, "q")
        .into_iter()
        .next()
        .unwrap_or_default();
    let text = text.trim();
    let mut groups = Vec::new();
    if text.chars().count() < 2 {
        return Ok(json!({ "groups": groups }));
    }
    if text.chars().count() > 100 {
        return Err(laravel::validation::InvalidInput::new()
            .with("q", crate::words::say(request, "server.searchTooLong"))
            .into());
    }
    for screen in screens {
        if let Some(group) = screen.lookup(request, text).await?
            && group["results"].as_array().is_some_and(|r| !r.is_empty())
        {
            groups.push(group);
        }
    }
    Ok(json!({ "groups": groups }))
}

/// The numbers next to the screens in the menu. A screen without a number is left out.
async fn badges(
    screens: &[Arc<dyn Screen>],
    request: &Request,
) -> laravel::Result<serde_json::Value> {
    let mut out = serde_json::Map::new();
    for screen in screens {
        let n = screen.badge(request).await?;
        if n != 0 {
            out.insert(screen.name().into(), n.into());
        }
    }
    Ok(json!({ "badges": out }))
}

// The tables of the roles.
laravel::db::migrations!(fn role_migrations = "migrations");

impl ServiceProvider for Panel {
    fn register(&self, app: &mut Registrar) {
        if let Err(problem) = self.check() {
            panic!("{problem}");
        }
        if self.roles.is_some() {
            // The tables of the roles come with them, so a panel without roles has none.
            app.migrations().add(role_migrations());
        }
        // The role screen, when roles have one.
        let role_screen = self.roles.as_ref().filter(|r| r.screen).map(|r| {
            Arc::new(rolescreen::Screen {
                permissions: self.permissions(),
                people: r.people.clone(),
                super_ids: r.super_ids.clone(),
            })
        });
        let guard = Guard {
            access: self.access.clone(),
            roles: self.roles.clone(),
            screen: role_screen.clone(),
            login: self.login.as_deref().map(Into::into),
            page: self.path.as_str().into(),
            api: format!("{}/api/", self.path).into(),
            csp: self.csp.as_str().into(),
            locale: self.locale.clone(),
        };
        let gate = match &self.roles {
            Some(_) => Roles::gate(),
            None => self.can.clone(),
        };
        let installed = Installed::new(&self.plugins).expect("the panel was checked");
        let theme = self
            .theme
            .resolve(&installed.presets)
            .expect("the panel was checked");
        let manifests = Arc::new(installed.manifests);
        let mut plugin_routes = Vec::new();
        let mut pages = Vec::new();
        for (plugin, manifest) in self.plugins.iter().zip(manifests.iter()) {
            if let Some(files) = &plugin.files {
                app.routing()
                    .assets(&format!("larakit-{}", manifest.id), *files);
                app.middleware()
                    .append(packed::Zipped::new(&manifest.id, *files));
            }
            for page in &plugin.pages {
                let mut page = page.clone();
                page.permission = format!("page.{}/{}", manifest.id, page.name);
                page.gate = gate.clone();
                pages.push((manifest.id.clone(), page));
            }
            if let Some(boot) = &plugin.boot {
                boot(app);
            }
            if let Some(routes) = &plugin.routes {
                let prefix = format!("{}/api/plugins/{}", self.path, manifest.id);
                plugin_routes.push((routes.clone(), prefix));
            }
        }
        let (user, mut notifications) = (self.user.clone(), self.notifications.clone());
        if let Some(n) = &mut notifications {
            n.gate = gate.clone();
        }
        let (user_menu, links) = (self.user_menu.clone(), self.links.clone());
        let (logout, gone) = (
            self.logout.clone(),
            self.login.clone().unwrap_or_else(|| "/".into()),
        );
        let (logo, logo_dark, icons) = (self.logo, self.logo_dark, self.icons.clone());
        let favicon = match self.favicon {
            "" => String::new(),
            path => format!(
                r#"<link rel="icon" href="{}">"#,
                path.replace('&', "&amp;").replace('"', "&quot;")
            ),
        };
        let (layout, days) = (self.layout.clone(), self.dates);
        let all = self.all_screens();
        let sees: dashboard::Sees = Arc::new(move |request: &Request, name: &str| {
            all.iter().any(|s| s.name() == name && s.visible(request))
        });
        let mut widgets = self.all_widgets();
        for w in &mut widgets {
            w.gate = gate.clone();
            w.sees = Some(sees.clone());
        }
        let widgets = Arc::new(widgets);
        let (name, path, screens) = (self.name.clone(), self.path.clone(), self.all_screens());
        for screen in &screens {
            screen.bind(gate.clone());
        }
        let mut own = self.pages.clone();
        for page in &mut own {
            page.bind(gate.clone());
            for w in &mut page.widgets {
                w.sees = Some(sees.clone());
            }
        }
        let own = Arc::new(own);
        let locale = self.locale.clone();
        app.routing().assets("larakit", laravel::embed!("assets"));
        app.middleware().append(packed::Packed);
        app.routing().web(move |route| {
            if let Some(logout) = &logout {
                let (logout, gone) = (logout.clone(), gone.clone());
                route.post(&format!("{path}/logout"), move |request: Request| {
                    let (logout, gone) = (logout.clone(), gone.clone());
                    async move {
                        logout(request).await?;
                        Ok::<_, laravel::Error>(laravel::http::Redirect::to(&gone).into_response())
                    }
                });
            }
            route.middleware(guard).group(|route| {
                let title = name.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                let root = path.clone();
                let (shell_locale, delay) = (locale.clone(), layout.loading_delay);
                route.get(&path, move |request: Request| {
                    let (title, path, icon) = (title.clone(), root.clone(), favicon.clone());
                    let (_, lang, dir, _) = shell_locale.resolve(Some(&request));
                    async move {
                        let (style, script) = (asset("larakit", "style.css"), asset("larakit", "app.js"));
                        Html::raw(format!(
                            r#"<!doctype html><html lang="{lang}" dir="{dir}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title}</title>{icon}<link rel="stylesheet" href="{style}"></head><body><div id="larakit" data-path="{path}" data-loading-delay="{delay}"></div><script type="module" src="{script}"></script></body></html>"#
                        ))
                        .into_response()
                        .with_header("cache-control", "no-cache")
                    }
                });
                let found = widgets.clone();
                route.get(
                    &format!("{path}/api/dashboard/{{widget}}"),
                    move |Params(name): Params<String>, request: Request| {
                        let widgets = found.clone();
                        async move {
                            match widgets.iter().find(|w| w.name == name) {
                                Some(widget) => widget.data(days, &request).await.map(Json),
                                None => Err(laravel::abort(404)),
                            }
                        }
                    },
                );
                if let Some(notifications) = &notifications {
                    let all = notifications.clone();
                    route.get(&format!("{path}/api/notifications"), move |request: Request| {
                        let all = all.clone();
                        async move { all.index(request).await.map(Json) }
                    });
                    let all = notifications.clone();
                    route.post(
                        &format!("{path}/api/notifications/read"),
                        move |request: Request| {
                            let all = all.clone();
                            async move { all.mark(request).await.map(Json) }
                        },
                    );
                }
                for (id, page) in &pages {
                    let page = page.clone();
                    let url = format!("{path}/api/plugins/{id}/pages/{}", page.name);
                    route.get(&url, move |request: Request| {
                        let page = page.clone();
                        async move { page.data(&request).await.map(Json) }
                    });
                }
                let counted = screens.clone();
                route.get(&format!("{path}/api/badges"), move |request: Request| {
                    let screens = counted.clone();
                    async move { badges(&screens, &request).await.map(Json) }
                });
                let searched = screens.clone();
                route.get(&format!("{path}/api/search"), move |request: Request| {
                    let screens = searched.clone();
                    async move { search(&screens, &request).await.map(Json) }
                });
                let (name, theme, layout, all) = (name.clone(), theme.clone(), layout.clone(), screens.clone());
                let listed = own.clone();
                let (signs_out, base) = (logout.is_some(), path.clone());
                let has_roles = role_screen.is_some();
                let panel_locale = locale.clone();
                route.get(&format!("{path}/api/panel"), move |request: Request| {
                    let (locale, _, dir, messages) = panel_locale.resolve(Some(&request));
                    let logout_label = messages
                        .get("nav.logout")
                        .cloned()
                        .unwrap_or_else(|| "Log out".into());
                    let plugins: Vec<_> = manifests
                        .iter()
                        .map(|m| {
                            let url = |file: &str| match file {
                                "" => String::new(),
                                file => asset(&format!("larakit-{}", m.id), file),
                            };
                            json!({
                                "id": m.id, "name": m.name, "version": m.version,
                                "script": url(&m.script), "style": url(&m.style),
                                "replaces": m.replaces, "bars": m.bars,
                            })
                        })
                        .collect();
                    let pages: Vec<_> = listed
                        .iter()
                        .filter(|page| page.allowed(&request))
                        .map(|page| page.define(&request))
                        .chain(pages
                        .iter()
                        .filter(|(_, page)| page.allowed(&request))
                        .map(|(id, page)| json!({ "type": format!("{id}/{}", page.name), "label": page.label, "icon": page.icon, "group": page.group })))
                        .collect();
                    let mut body = json!({
                        "logo": logo, "logoDark": logo_dark, "icons": icons,
                        "locale": locale, "dir": dir, "messages": messages,
                        "userMenu": Link::define(&user_menu, &request).into_iter().chain(signs_out.then(|| json!({ "label": logout_label, "href": format!("{base}/logout"), "icon": "logout", "post": true }))).collect::<Vec<_>>(), "links": Link::define(&links, &request),
                        "notifications": notifications.as_ref().filter(|n| n.allowed(&request)).map(Notifications::define),
                        "pages": pages,
                        "plugins": plugins,
                        "protocol": 1, "name": name, "theme": theme, "layout": layout, "dates": days,
                        "roles": (has_roles && rolescreen::open(&request)).then(|| json!({ "icon": "shield" })),
                        "preview": request.extension::<roles::Granted>().and_then(|g| g.preview.as_ref()).map(|p| json!({ "role": p.0, "label": p.1 })),
                        "dashboard": widgets.iter().filter(|w| w.allowed(&request)).map(Widget::define).collect::<Vec<_>>(),
                    });
                    let find = user.clone();
                    let all = all.clone();
                    // A roles field lists the roles, which are read from the database first.
                    let choose = has_roles && rolescreen::open(&request);
                    async move {
                        let request = if choose {
                            let choices = rolesfield::choices(&request).await;
                            let mut request = request.into_http();
                            request.extensions_mut().insert(choices);
                            Request::from_http(request)
                        } else {
                            request
                        };
                        body["resources"] = all.iter().filter(|s| s.visible(&request)).map(|s| s.define(&request)).collect();
                        body["user"] = match find {
                            Some(find) => json!(find(request).await?),
                            None => serde_json::Value::Null,
                        };
                        Ok::<_, laravel::Error>(Json(body))
                    }
                });
                if let Some(screen) = &role_screen {
                    rolescreen::routes(route, &path, screen.clone());
                }
                for screen in screens {
                    screen.routes(route, &path);
                }
                for page in own.iter() {
                    page.routes(route, &path);
                }
                for (routes, prefix) in plugin_routes {
                    routes(route, &prefix);
                }
            });
        });
    }
}
