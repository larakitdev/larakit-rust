//! Admin panels for Laravel for Rust.
pub mod action;
mod ask;
mod auth;
mod bar;
mod choice;
mod column;
mod commands;
mod custom;
mod dashboard;
mod data;
mod dates;
mod filter;
mod form;
mod hash;
mod hooks;
mod inertia_pages;
mod infolist;
mod labels;
mod layout;
mod locale;
mod packed;
mod page;
mod permission;
mod plugin;
mod relation_manager;
mod resource;
mod rich;
mod roles;
mod roles_screen;
mod rolesfield;
mod tenancy;
mod theme;
mod words;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

pub use auth::{AuthPages, auth};
use bar::FindVisitor;
pub use bar::{ICONS, Link, Notification, Notifications, Visitor};
pub use choice::{Choice, nothing, select, select_from, select_many, select_search};
pub use dashboard::{
    Point, Series, Stat, Widget, area_chart, area_chart_with_request, area_series,
    area_series_with_request, bar_chart, bar_chart_with_request, bar_series,
    bar_series_with_request, column_chart, column_chart_with_request, column_series,
    column_series_with_request, custom_widget, custom_widget_with_request, doughnut_chart,
    doughnut_chart_with_request, line_chart, line_chart_with_request, line_series,
    line_series_with_request, list, list_with_request, pie_chart, pie_chart_with_request, stats,
    stats_with_request, widget_filter,
};
pub use data::{DataResource, json_column};
pub use dates::{DateRange, dates};
pub use filter::{
    Filter, custom_filter, date_filter, empty_filter, select_filter, select_filter_from,
    toggle_filter, yes_no_filter,
};
pub use form::{
    CREATE, EDIT, FILLED, Group, Item, OneOf, callout, checkbox, checkbox_list, code_editor,
    date_picker, date_time_picker, fieldset, grid, hidden_field, key_value, markdown_editor,
    one_time_code, radio, repeater, section, slider, step, tab, tabs, tags_input, time_picker,
    toggle, toggle_buttons, wizard,
};
pub use hooks::{HOOKS, HookButton, HookItem};
pub use infolist::{
    Entry, InfolistItem, badge_entry, bool_entry, code_entry, color_entry, icon_entry, image_entry,
    key_value_entry, markdown_entry, repeatable_entry, rich_entry, text_entry,
};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel::http::{IntoResponse, Json, Method, Middleware, Next, Request, Response, StatusCode};
use laravel::routing::Params;
use laravel::view::Html;
pub use layout::{Layout, PARTS};
pub use locale::LOCALES;
pub use page::Page;
pub use permission::{Permission, user_id};
use plugin::{Installed, segment};
pub use plugin::{Plugin, Preset};
pub use relation_manager::{RelationManager, has_many, parent_record, relation_manager};
pub use resource::{
    Button, Column, ColumnName, Field, GroupBy, ImportColumn, Resource, Screen, Summary, Tab,
    badge, boolean, color, contains, custom, custom_field, file_upload, image, record, rich_editor,
    text, text_input, textarea,
};
pub use roles::{
    Role, Roles, delete_role, delete_role_for_tenant, get_role_for_tenant, give_role,
    give_role_for_tenant, list_roles, roles_of, roles_of_for_tenant, save_role,
    save_role_for_tenant, take_role, take_role_for_tenant,
};
pub use roles_screen::RolesScreen;
pub use rolesfield::roles_field;
use serde_json::json;
pub use tenancy::{IntoTenancy, Tenancy, Tenant, tenant, tenant_id};
pub use theme::{PRESETS, TOKENS, Theme, Tokens};

/// Reads a text as a typed key or value. One that can't be read returns `None`.
pub(crate) fn parse_key<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_value(json!(text))
        .or_else(|_| serde_json::from_str(text))
        .ok()
}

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
    topbar_actions: Vec<Arc<action::Action<()>>>,
    hooks: BTreeMap<&'static str, Vec<HookItem>>,
    notifications: Option<Notifications>,
    logo: &'static str,
    logo_dark: &'static str,
    favicon: &'static str,
    icons: bar::Icons,
    can: permission::Gate,
    roles: Option<Roles>,
    roles_screen: Option<RolesScreen>,
    tenancy: Option<Tenancy>,
    login: Option<String>,
    logout: Option<bar::SignOut>,
    auth: Option<auth::AuthPages>,
    csp: String,
    locale: locale::LocaleConfig,
    /// The application's components for parts of the layout, such as `brand` → `PanelBrand`.
    parts: BTreeMap<&'static str, &'static str>,
}

#[derive(Clone)]
struct Guard {
    access: Access,
    roles: Option<Roles>,
    tenancy: Option<Tenancy>,
    roles_screen: Option<RolesScreen>,
    login: Option<Arc<str>>,
    /// Whether the panel has its own sign-in page.
    own_login: bool,
    /// The panel's own path, and its API's.
    page: Arc<str>,
    api: Arc<str>,
    csp: Arc<str>,
    locale: locale::LocaleConfig,
}

/// The parts of the panel's layout that [`Panel::part`] can give to the application's own component:
/// the brand, every part a plugin can replace ([`PARTS`]), and `error`, the body of `larakit/Error` (a page of
/// the panel that is forbidden, not found or failed). Part of the protocol (`protocol/conformance/parts.json`).
pub const LAYOUT_PARTS: [&str; 24] = [
    "brand",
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
    "error",
];

/// The policy of the panel's page: only its own scripts, and nothing may frame it.
pub const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; font-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

impl Guard {
    fn apply_headers(&self, response: &mut Response, page: bool, api: bool) {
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
    }
}

impl Middleware for Guard {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let mut request = permission::log_in(request).await;
        let (_, _, _, messages) = self.locale.resolve(Some(&request));
        request
            .extensions_mut()
            .insert(words::Words(Some(Arc::new(messages))));
        let (api, page) = (
            request.path().starts_with(&*self.api),
            // The embedded panel's page keeps its policy until it is removed.
            request.path().trim_end_matches('/') == format!("{}/embedded", self.page),
        );
        if !(self.access)(&request) {
            // Signed in, but `access` says no: the sign-in page would only send them back.
            if self.own_login && permission::user_id(&request).is_some() {
                return Err(laravel::abort(403));
            }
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
        let (request, active_tenant) = match &self.tenancy {
            Some(tenancy) => match tenancy.resolve(request, api).await {
                Ok(resolved) => resolved,
                Err(Ok(mut resp)) => {
                    self.apply_headers(&mut resp, page, api);
                    return Ok(resp);
                }
                Err(Err(err)) => return Err(err),
            },
            None => (request, None),
        };
        let mut request = match &self.roles {
            Some(roles) => roles.grant(request).await,
            None => request,
        };
        // The roles field follows the rules of the roles screen.
        if let Some(screen) = &self.roles_screen {
            request.extensions_mut().insert(screen.clone());
        }
        // The panel seen as a role: its permissions, and nothing saved. A JSON request may say the role; the
        // session keeps the one chosen with "See the panel as this role" (POST {panel}/preview).
        let header = request
            .header("x-larakit-as")
            .filter(|_| api)
            .map(str::to_owned);
        let kept = header.is_none();
        let previewing = match header {
            Some(name) => Some(name),
            // Starting or ending a preview, or choosing a tenant (which ends it), is not a change the preview
            // would refuse.
            None if request.path() == format!("{}/preview", self.page)
                || request.path() == format!("{}/tenant", self.page) =>
            {
                None
            }
            None => request
                .extension::<laravel::session::Session>()
                .and_then(|s| s.get::<String>(roles::PREVIEW_KEY)),
        };
        if let (Some(_), Some(name)) = (&self.roles, previewing) {
            let Some(screen) = &self.roles_screen else {
                return Err(laravel::abort(403));
            };
            match screen.preview(&request, &name).await {
                Ok(as_role) => {
                    request.extensions_mut().insert(as_role);
                    if !matches!(*request.method(), Method::GET | Method::HEAD) {
                        let message = words::say(&request, "roles.previewOnly");
                        let mut response = if api {
                            Json(json!({ "message": message }))
                                .into_response()
                                .with_status(403)
                        } else {
                            inertia_pages::flash("danger", message)?;
                            laravel::http::Redirect::back().status(303).into_response()
                        };
                        self.apply_headers(&mut response, page, api);
                        return Ok(response);
                    }
                }
                // The role is gone, or the visitor no longer holds all of it: the preview ends by itself, as a
                // tenant that was taken away does, instead of shutting the visitor out of the panel.
                Err(Err(gone))
                    if kept
                        && matches!(
                            gone.status(),
                            StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
                        ) =>
                {
                    if let Some(session) = request.extension::<laravel::session::Session>() {
                        session.forget(roles::PREVIEW_KEY);
                    }
                }
                Err(answer) => {
                    let mut response = answer?;
                    self.apply_headers(&mut response, page, api);
                    return Ok(response);
                }
            }
        }
        let mut response = roles::scope_tenant(active_tenant, next.run(request)).await;
        self.apply_headers(&mut response, page, api);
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
            topbar_actions: Vec::new(),
            hooks: BTreeMap::new(),
            notifications: None,
            logo: "",
            logo_dark: "",
            favicon: "",
            icons: bar::Icons::new(),
            can: None,
            roles: None,
            roles_screen: None,
            tenancy: None,
            login: None,
            logout: None,
            auth: None,
            csp: CSP.into(),
            parts: BTreeMap::new(),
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

    /// Sets embedded `<locale>.json` (or `vendor/larakit/<locale>.json`) override or custom language files.
    pub fn lang_fs(mut self, fs: laravel::embed::Embedded) -> Self {
        self.locale.lang_fs = Some(fs);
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

    /// Draws a part of the panel's layout with the application's own React component:
    /// `.part("brand", "PanelBrand")` is `resources/js/larakit/components/PanelBrand.tsx`. The parts are
    /// [`LAYOUT_PARTS`]. The component gets what Larakit's own drawing gets, typed by `@larakit/react`
    /// (`BrandProps`, `TableProps`, … one for each part, in `LayoutPartProps`), with `data`, `partKey` and that
    /// drawing as `Default`. An item's own `.component(...)` comes before the `cell`, `field` and `section` parts,
    /// which get the item's `.props(...)` as `data`. `larakit:doctor` checks that the file is there.
    pub fn part(mut self, part: &'static str, component: &'static str) -> Self {
        self.parts.insert(part, component);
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

    /// Enables the built-in `#/roles` management screen for database-backed roles and
    /// permissions (opt-in).
    pub fn roles_screen(self) -> Self {
        self.roles_screen_with(RolesScreen::new())
    }

    /// Enables the built-in `#/roles` management screen with a custom [`RolesScreen`] config.
    pub fn roles_screen_with(mut self, screen: RolesScreen) -> Self {
        self.roles_screen = Some(screen);
        self
    }

    /// Enables multi-tenancy using a [`Tenancy`] config or an async tenant resolver closure.
    pub fn tenancy(mut self, tenancy: impl IntoTenancy) -> Self {
        self.tenancy = Some(tenancy.into_tenancy());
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
        for a in &self.topbar_actions {
            list.push(Permission::new(
                format!("topbar.action.{}", a.name),
                a.label,
                "Topbar",
            ));
        }
        for items in self.hooks.values() {
            for item in items {
                if let Some(a) = item.action_ref() {
                    list.push(Permission::new(
                        format!("hook.action.{}", a.name),
                        a.label,
                        "Hooks",
                    ));
                }
            }
        }
        let mut seen = HashSet::with_capacity(list.len());
        list.retain(|p| seen.insert(p.name.clone()));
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

    /// Gives the panel its own sign-in page, password reset and profile, for the users of the
    /// session guard: `.auth(larakit::auth::<User>())`. Guests then go to its sign-in page, so
    /// [`Panel::login`] is not needed.
    pub fn auth(mut self, pages: AuthPages) -> Self {
        self.auth = Some(pages);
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

    /// Adds a server action button to the topbar (`topbar.action.{name}` permission).
    pub fn topbar_action(mut self, action: action::Action<()>) -> Self {
        self.topbar_actions.push(Arc::new(action));
        self
    }

    /// Adds multiple server action buttons to the topbar.
    pub fn topbar_actions(mut self, actions: impl IntoIterator<Item = action::Action<()>>) -> Self {
        self.topbar_actions
            .extend(actions.into_iter().map(Arc::new));
        self
    }

    /// Registers a declarative item into a named UI render hook slot (see [`HOOKS`]).
    pub fn render_hook(mut self, hook: &'static str, item: impl Into<HookItem>) -> Self {
        self.hooks.entry(hook).or_default().push(item.into());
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
        for (part, component) in &self.parts {
            if !LAYOUT_PARTS.contains(part) {
                return Err(format!(
                    "larakit: there is no part {part:?} of the layout; there are {}",
                    LAYOUT_PARTS.join(", ")
                ));
            }
            custom::check(&format!("part {part}"), component, None, "")?;
            if component.is_empty() {
                return Err(format!("larakit: part {part}: name its component"));
            }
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
        if let Some(auth) = &self.auth {
            if self.login.is_some() {
                return Err(
                    "larakit: auth has its own sign-in page, so it takes the place of login".into(),
                );
            }
            auth.check(&self.path)?;
        }
        bar::check_icons(&self.icons)?;
        for link in self.links.iter().chain(&self.user_menu) {
            link.check(&self.icons)?;
        }
        for (i, a) in self.topbar_actions.iter().enumerate() {
            if a.name.is_empty() || self.topbar_actions[..i].iter().any(|b| b.name == a.name) {
                return Err(format!(
                    "larakit: topbar action {:?} needs a unique name",
                    a.name
                ));
            }
            action::check_panel_action("topbar action", a, &self.icons, &installed)?;
        }
        hooks::check_hooks(&self.hooks, &self.icons, &installed)?;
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
            for icon in widget.icons() {
                bar::check_icon(&self.icons, icon)?;
            }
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
        for screen in &self.all_screens() {
            if !segment(screen.name()) || seen.contains(&screen.name()) {
                return Err(format!(
                    "larakit: resource name {:?} is invalid, reserved or used twice",
                    screen.name()
                ));
            }
            seen.push(screen.name());
            screen.check()?;
            if screen.roles_field() && (self.roles.is_none() || self.roles_screen.is_none()) {
                return Err(format!(
                    "larakit: {}: the roles field needs roles and the roles screen",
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
        let roles = self
            .roles_screen
            .as_ref()
            .map(|r| Arc::new(r.clone()) as Arc<dyn Screen>);
        self.screens
            .iter()
            .chain(more)
            .cloned()
            .chain(roles)
            .collect()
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
        app.instance(commands::Setup {
            login: self.login_path(),
            auth: self.auth.clone(),
            gated: self.can.is_some(),
            roles: self.roles.is_some(),
            csp: self.csp.clone(),
            components: self
                .screens
                .iter()
                .flat_map(|s| s.components())
                .chain(self.parts.values().map(|c| (*c).to_owned()))
                .collect(),
        });
        app.commands()
            .add::<commands::MakeUser>()
            .add::<commands::Doctor>();
        if self.roles.is_some() || self.roles_screen.is_some() {
            // The tables of the roles come with them, so a panel without roles has none.
            app.migrations().add(role_migrations());
        }
        if let Some(rs) = &self.roles_screen {
            let supers = self
                .roles
                .as_ref()
                .map(|r| r.super_ids())
                .unwrap_or_default();
            rs.set_permissions(self.permissions(), supers);
        }
        let roles_screen = self.roles_screen.clone();
        let guard = Guard {
            access: self.access.clone(),
            roles: self.roles.clone(),
            tenancy: self.tenancy.clone(),
            roles_screen: self.roles_screen.clone(),
            login: self.login_path().map(Into::into),
            own_login: self.auth.is_some(),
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
        let auth_pages = self.auth.clone().map(Arc::new);
        let user = self
            .user
            .clone()
            .or_else(|| auth_pages.as_ref().map(|a| a.visitor()));
        let profile = auth_pages.as_ref().is_some_and(|a| !a.no_profile);
        let mut notifications = self.notifications.clone();
        if let Some(n) = &mut notifications {
            n.gate = gate.clone();
        }
        let (user_menu, links) = (self.user_menu.clone(), self.links.clone());
        let topbar_actions = Arc::new(self.topbar_actions.clone());
        let hooks = Arc::new(self.hooks.clone());
        let (logout, gone) = (
            self.logout
                .clone()
                .or_else(|| auth_pages.as_ref().map(|a| a.sign_out())),
            self.login_path().unwrap_or_else(|| "/".into()),
        );
        let (logo, logo_dark, icons) = (self.logo, self.logo_dark, self.icons.clone());
        let parts = json!(self.parts);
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
        let (auth_locale, auth_theme, auth_name) = (locale.clone(), theme.clone(), name.clone());
        app.routing().web(move |route| {
            if let Some(pages) = &auth_pages {
                auth_routes(route, pages, &path, AuthLook {
                    name: auth_name.clone(),
                    theme: serde_json::to_value(&auth_theme).unwrap_or_default(),
                    logo,
                    logo_dark,
                    locale: auth_locale.clone(),
                });
            }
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
            // An address under the API that no handler answers is not found, for a guest too.
            route.any(&format!("{path}/api/{{*rest}}"), |_: Request| async { Err::<Response, _>(laravel::abort(404)) });
            route.middleware(guard).group(|route| {
                let title = name.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                let root = path.clone();
                let (shell_locale, delay) = (locale.clone(), layout.loading_delay);
                // The embedded panel stays at an address of its own until it is removed (0.5).
                route.get(&format!("{path}/embedded"), move |request: Request| {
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
                let bar_actions = topbar_actions.clone();
                let bar_gate = gate.clone();
                route.post(
                    &format!("{path}/api/topbar/actions/{{action}}"),
                    move |Params(name): Params<String>, request: Request| {
                        let actions = bar_actions.clone();
                        let gate = bar_gate.clone();
                        async move {
                            let found = actions.iter().find(|a| a.name == name).map(Arc::as_ref);
                            action::run_panel_action(
                                found,
                                true,
                                &gate,
                                &format!("topbar.action.{name}"),
                                request,
                            )
                            .await
                            .map(Json)
                        }
                    },
                );
                let hook_map = hooks.clone();
                let hook_gate = gate.clone();
                route.post(
                    &format!("{path}/api/hooks/actions/{{action}}"),
                    move |Params(name): Params<String>, request: Request| {
                        let hooks = hook_map.clone();
                        let gate = hook_gate.clone();
                        async move {
                            hooks::execute_hook_action(&hooks, &gate, &name, request)
                                .await
                                .map(Json)
                        }
                    },
                );
                let (name, theme, layout, all) = (name.clone(), theme.clone(), layout.clone(), screens.clone());
                let listed = own.clone();
                let plugin_pages = pages.clone();
                let (signs_out, base) = (logout.is_some(), path.clone());
                let has_roles = roles_screen.is_some();
                let panel_locale = locale.clone();
                let (panel_topbar_actions, panel_hooks, panel_gate) =
                    (topbar_actions.clone(), hooks.clone(), gate.clone());
                let define: inertia_pages::Definition = Arc::new(move |request: Request| {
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
                            let mut entry = json!({
                                "id": m.id, "name": m.name, "version": m.version,
                                "script": url(&m.script), "style": url(&m.style),
                                "replaces": m.replaces, "bars": m.bars,
                            });
                            if !m.hooks.is_empty() {
                                entry["hooks"] = json!(m.hooks);
                            }
                            entry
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
                        "userMenu": profile.then(|| json!({ "label": messages.get("auth.profile").cloned().unwrap_or_else(|| "Profile".into()), "href": "#/profile", "icon": "user" })).into_iter().chain(Link::define(&user_menu, &request)).chain(signs_out.then(|| json!({ "label": logout_label, "href": format!("{base}/logout"), "icon": "logout", "post": true }))).collect::<Vec<_>>(), "links": Link::define(&links, &request),
                        "notifications": notifications.as_ref().filter(|n| n.allowed(&request)).map(Notifications::define),
                        "pages": pages,
                        "plugins": plugins,
                        "protocol": 1, "name": name, "theme": theme, "layout": layout, "dates": days,
                        "parts": parts,
                        "dashboard": widgets.iter().filter(|w| w.allowed(&request)).map(|w| w.define(&request)).collect::<Vec<_>>(),
                    });
                    let bar_actions: Vec<_> = panel_topbar_actions
                        .iter()
                        .filter(|a| {
                            permission::allows(
                                &panel_gate,
                                &request,
                                &format!("topbar.action.{}", a.name),
                            ) && a.allowed(&request, &())
                        })
                        .map(|a| a.define(&request))
                        .collect();
                    if profile {
                        body["profile"] = json!(true);
                    }
                    if !bar_actions.is_empty() {
                        body["topbarActions"] = serde_json::Value::Array(bar_actions);
                    }
                    if let Some(seen_as) = request.extension::<roles::Granted>().and_then(|g| g.preview.clone()) {
                        body["preview"] = json!(seen_as);
                    }
                    let rendered_hooks = hooks::define_hooks(&panel_hooks, &panel_gate, &request);
                    if !rendered_hooks.is_empty() {
                        body["hooks"] = serde_json::Value::Object(rendered_hooks);
                    }
                    if let Some(allowed) = request.extension::<tenancy::AllowedTenants>() {
                        let tenancy_payload = tenancy::PanelTenancy {
                            enabled: true,
                            tenants: &allowed.0,
                            active: tenancy::tenant_id(&request),
                        };
                        body["tenancy"] = serde_json::to_value(tenancy_payload)
                            .expect("tenancy payload always serializes");
                    }
                    let find = user.clone();
                    let all = all.clone();
                    // A roles field lists the roles, which are read from the database first.
                    let choose = has_roles && request.extension::<RolesScreen>().is_some_and(|s| s.can_update(&request));
                    Box::pin(async move {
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
                        Ok::<_, laravel::Error>(body)
                    })
                });
                let panel = define.clone();
                route.get(&format!("{path}/api/panel"), move |request: Request| {
                    let panel = panel.clone();
                    async move { panel(request).await.map(Json) }
                });
                if let Some(pages) = auth_pages.as_ref().filter(|a| !a.no_profile) {
                    profile_routes(route, pages, &path);
                }
                for screen in &screens {
                    screen.clone().routes(route, &path);
                }
                for page in own.iter() {
                    page.routes(route, &path);
                }
                for (routes, prefix) in plugin_routes {
                    routes(route, &prefix);
                }
                // The Inertia pages, whose 403, 404 and 500 are the panel's own page.
                let errors = inertia_pages::ErrorPages { path: path.as_str().into(), panel: Some(define.clone()) };
                route.middleware(errors).group(|route| {
                    inertia_pages::panel_routes(route, &path, define.clone(), &own, &plugin_pages, auth_pages.as_ref().is_some_and(|a| !a.no_profile), roles_screen.clone());
                    for screen in &screens {
                        screen.clone().pages(route, &path, define.clone());
                    }
                    // Any other address in the panel is not found.
                    route.any(&format!("{path}/{{*rest}}"), |_: Request| async { Err::<Response, _>(laravel::abort(404)) });
                });
            });
        });
    }
}

impl Panel {
    /// Where guests sign in: the panel's own sign-in page, or [`Panel::login`].
    fn login_path(&self) -> Option<String> {
        match &self.auth {
            Some(auth) => Some(auth.login_path(&self.path)),
            None => self.login.clone(),
        }
    }
}

/// How the pages of a guest look.
#[derive(Clone)]
struct AuthLook {
    name: String,
    theme: serde_json::Value,
    logo: &'static str,
    logo_dark: &'static str,
    locale: locale::LocaleConfig,
}

/// The pages of a guest: signing in, and the forms of a forgotten password.
fn auth_routes(
    route: &mut laravel::routing::Router,
    pages: &Arc<AuthPages>,
    path: &str,
    look: AuthLook,
) {
    let login = pages.login_path(path);
    let look = Arc::new(look);
    let speak = auth::Speak(look.locale.clone());
    let path = path.to_owned();
    route.middleware(speak).group(|route| {
        let reset = !pages.no_reset;
        let info = {
            let (look, home, login) = (look.clone(), path.clone(), login.clone());
            Arc::new(move |request: &Request| {
                let (locale, _, dir, messages) = look.locale.resolve(Some(request));
                json!({
                    "protocol": 1, "name": look.name, "logo": look.logo, "logoDark": look.logo_dark,
                    "theme": look.theme, "locale": locale, "dir": dir, "messages": messages,
                    "login": login, "home": home, "reset": reset,
                })
            })
        };
        let page = |kind: &'static str| {
            let (info, home) = (info.clone(), path.clone());
            move |request: Request| {
                let (info, home) = (info.clone(), home.clone());
                async move {
                    if kind == "login" && AuthPages::signed_in(&request).await {
                        return laravel::http::Redirect::to(&home).into_response();
                    }
                    inertia_pages::auth_page(kind, info(&request), &request)
                        .with_header("cache-control", "no-store")
                }
            }
        };
        route.get(&login, page("login"));
        let defined = info.clone();
        route.get(&format!("{path}/api/auth"), move |request: Request| {
            let info = defined.clone();
            async move {
                Json(info(&request))
                    .into_response()
                    .with_header("cache-control", "no-store")
            }
        });
        let (signs, home) = (pages.clone(), path.clone());
        route.post(
            &format!("{path}/api/auth/login"),
            move |request: Request| {
                let (pages, home) = (signs.clone(), home.clone());
                async move { pages.sign_in(&home, request).await }
            },
        );
        if !pages.no_reset {
            route.get(&format!("{path}/forgot-password"), page("forgot"));
            route.get(&format!("{path}/reset-password/{{token}}"), page("reset"));
            let (asks, home) = (pages.clone(), path.clone());
            route.post(
                &format!("{path}/api/auth/forgot"),
                move |request: Request| {
                    let (pages, home) = (asks.clone(), home.clone());
                    async move { pages.forgot(&home, request).await }
                },
            );
            let (resets, home) = (pages.clone(), path.clone());
            route.post(
                &format!("{path}/api/auth/reset"),
                move |request: Request| {
                    let (pages, home) = (resets.clone(), home.clone());
                    async move { pages.reset(&home, request).await.map(Json) }
                },
            );
        }
    });
}

/// The profile of who is signed in, behind the panel's guard.
fn profile_routes(route: &mut laravel::routing::Router, pages: &Arc<AuthPages>, path: &str) {
    let shows = pages.clone();
    route.get(&format!("{path}/api/profile"), move |request: Request| {
        let pages = shows.clone();
        async move { pages.profile(request).await.map(Json) }
    });
    let saves = pages.clone();
    route.post(&format!("{path}/api/profile"), move |request: Request| {
        let pages = saves.clone();
        async move { pages.save_profile(request).await.map(Json) }
    });
    let changes = pages.clone();
    route.post(
        &format!("{path}/api/profile/password"),
        move |request: Request| {
            let pages = changes.clone();
            async move { pages.save_password(request).await }
        },
    );
}
