//! Admin panels for Laravel for Rust.
pub mod action;
mod ask;
mod auth;
mod bar;
mod choice;
mod chosen;
mod column;
mod commands;
mod custom;
mod dashboard;
mod data;
mod dates;
mod filter;
mod form;
mod hash;
mod headers;
mod hooks;
mod inertia_pages;
mod infolist;
mod input;
mod labels;
mod layout;
mod locale;
mod mode;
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
mod typed_column;
mod typed_entry;
mod typed_field;
mod words;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

pub use auth::{AppSignIn, AuthPages, SignIn, app_auth, auth};
use bar::FindVisitor;
pub use bar::{ICONS, Link, Notification, Notifications, Visitor};
pub use choice::{Choice, nothing, select, select_from, select_many, select_search};
pub use dashboard::{
    Point, Series, Stat, Widget, area_chart, area_chart_with_request, area_series,
    area_series_with_request, bar_chart, bar_chart_with_request, bar_series,
    bar_series_with_request, column_chart, column_chart_with_request, column_series,
    column_series_with_request, component_widget, component_widget_with_request, custom_widget,
    custom_widget_with_request, doughnut_chart, doughnut_chart_with_request, line_chart,
    line_chart_with_request, line_series, line_series_with_request, list, list_with_request,
    pie_chart, pie_chart_with_request, stats, stats_with_request, widget_filter,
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
pub use layout::{Layout, PARTS};
pub use locale::LOCALES;
pub use page::Page;
pub use permission::{Permission, user_id};
use plugin::{Installed, segment};
pub use plugin::{Plugin, Preset};
pub use relation_manager::{RelationManager, has_many, parent_record, relation_manager};
pub use resource::{
    Button, Column, ColumnName, Field, GroupBy, ImportColumn, PageLoader, PageRequestLoader, Plain,
    RESOURCE_PAGES, Resource, ResourcePage, Screen, Summary, Tab, Text, badge, boolean, color,
    contains, custom, custom_field, file_upload, image, record, rich_editor, text, text_input,
    textarea,
};
pub use roles::{
    Role, Roles, delete_role, delete_role_for_tenant, get_role, get_role_for_tenant, give_role,
    give_role_for_tenant, list_roles, list_roles_for_tenant, roles_of, roles_of_for_tenant,
    save_role, save_role_for_tenant, take_role, take_role_for_tenant,
};
pub use roles_screen::RolesScreen;
pub use rolesfield::roles_field;
use serde_json::json;
pub use tenancy::{IntoTenancy, Tenancy, Tenant, tenant, tenant_id};
pub use theme::{PRESETS, TOKENS, Theme, Tokens};
pub use typed_column::{ColorColumn, IconColumn, ImageColumn, TextColumn, Typed, YesOrNo};
pub use typed_entry::{
    BadgeEntry, BoolEntry, CodeEntry, ColorEntry, IconEntry, ImageEntry, KeyValueEntry,
    MarkdownEntry, RepeatableEntry, RichEntry, TextEntry,
};
pub use typed_field::{
    Checkbox, CheckboxList, CodeEditor, CustomField, DatePicker, DateTimePicker, FileUpload,
    HiddenField, KeyValue, MarkdownEditor, OneTimeCode, Radio, Repeater, RichEditor, RolesField,
    Select, SelectFrom, SelectMany, SelectSearch, Slider, TagsInput, TextInput, Textarea,
    TimePicker, Toggle, ToggleButtons,
};

/// The version of Larakit the application is built with, such as `"0.5.0"`.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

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
    menu_groups: Vec<&'static str>,
    dates: u32,
    plugins: Vec<Plugin>,
    /// Marks the panel in which [`Plugin::check`] tests a plugin, which has no sign-in.
    plugin_alone: bool,
    user: Option<FindVisitor>,
    user_menu: Vec<Link>,
    links: Vec<Link>,
    topbar_actions: Vec<Arc<action::Action<()>>>,
    hooks: BTreeMap<&'static str, Vec<HookItem>>,
    notifications: Option<Notifications>,
    logo: &'static str,
    logo_dark: &'static str,
    icons: bar::Icons,
    can: permission::Gate,
    roles: Option<Roles>,
    roles_screen: Option<RolesScreen>,
    tenancy: Option<Tenancy>,
    auth: Option<auth::SignIn>,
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
    /// Where guests sign in, if anywhere.
    login: Option<Arc<str>>,
    /// The panel's own path, and its API's.
    page: Arc<str>,
    api: Arc<str>,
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

impl Middleware for Guard {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let mut request = permission::log_in(request).await;
        form::clean_nul(&mut request);
        let (_, _, _, messages) = self.locale.resolve(Some(&request));
        request
            .extensions_mut()
            .insert(words::Words(Some(Arc::new(messages))));
        let api = request.path().starts_with(&*self.api);
        if !(self.access)(&request) {
            // Signed in, but `access` says no: the sign-in page would only send them back.
            if permission::user_id(&request).is_some() {
                return Err(laravel::abort(403));
            }
            return match &self.login {
                // The UI keeps an open form and says where to sign in again.
                Some(login) if api => Ok(Json(
                    json!({ "message": words::say(&request, "page.signedOut"), "login": &**login }),
                )
                .into_response()
                .with_status(401)),
                Some(login) => {
                    // The sign-in goes back to the page.
                    if *request.method() == Method::GET
                        && let Ok(session) = request.session()
                    {
                        session.put(auth::INTENDED, request.full_url());
                    }
                    // An Inertia visit loads the sign-in page in full: it may be the application's, with
                    // another root view.
                    Ok(match request.header("x-inertia") {
                        Some(_) => {
                            ().into_response()
                                .with_status(409)
                                .with_header("x-inertia-location", &**login)
                        }
                        None => laravel::http::Redirect::to(&**login).into_response(),
                    })
                }
                None => Err(laravel::abort(403)),
            };
        }
        let (request, active_tenant) = match &self.tenancy {
            Some(tenancy) => match tenancy.resolve(request).await {
                Ok(resolved) => resolved,
                Err(Ok(resp)) => return Ok(resp),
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
        // The panel seen as a role: its permissions, and nothing saved. The session keeps the one chosen with "See the
        // panel as this role" (POST {panel}/preview). Starting or ending a preview, choosing a tenant (which ends it)
        // or choosing light or dark is not a change the preview would refuse.
        let previewing = match request.path() {
            at if at == format!("{}/preview", self.page)
                || at == format!("{}/tenant", self.page)
                || at == format!("{}/mode", self.page) =>
            {
                None
            }
            _ => request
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
                        let response = if api {
                            Json(json!({ "message": message }))
                                .into_response()
                                .with_status(403)
                        } else {
                            inertia_pages::flash("danger", message)?;
                            laravel::http::Redirect::back().status(303).into_response()
                        };
                        return Ok(response);
                    }
                }
                // The role is gone, or the visitor no longer holds all of it: the preview ends by itself, as a
                // tenant that was taken away does, instead of shutting the visitor out of the panel.
                Err(Err(gone))
                    if matches!(gone.status(), StatusCode::FORBIDDEN | StatusCode::NOT_FOUND) =>
                {
                    if let Some(session) = request.extension::<laravel::session::Session>() {
                        session.forget(roles::PREVIEW_KEY);
                    }
                }
                Err(answer) => return answer,
            }
        }
        Ok(roles::scope_tenant(active_tenant, next.run(request)).await)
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
            menu_groups: Vec::new(),
            dates: 0,
            plugins: Vec::new(),
            plugin_alone: false,
            user: None,
            user_menu: Vec::new(),
            links: Vec::new(),
            topbar_actions: Vec::new(),
            hooks: BTreeMap::new(),
            notifications: None,
            logo: "",
            logo_dark: "",
            icons: bar::Icons::new(),
            can: None,
            roles: None,
            roles_screen: None,
            tenancy: None,
            auth: None,
            csp: String::new(),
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

    /// A Content-Security-Policy that every answer of the panel carries, unless it has one already. Larakit sends
    /// none by default: the panel's pages are drawn by the application's root view and Vite bundle, so the policy is
    /// the application's, here or in its own middleware. `larakit:doctor` warns in production when there is none.
    pub fn csp(mut self, policy: impl Into<String>) -> Self {
        self.csp = policy.into();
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

    /// Enables the built-in `{panel}/roles` management screen for database-backed roles and
    /// permissions (opt-in).
    pub fn roles_screen(self) -> Self {
        self.roles_screen_with(RolesScreen::new())
    }

    /// Enables the built-in `{panel}/roles` management screen with a custom [`RolesScreen`] config.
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
                list.extend(page.permissions_as(name, "Pages", page.label));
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
        for items in self.all_hooks().values() {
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

    /// Who signs people in. `.auth(larakit::auth::<User>())` gives the panel its own sign-in page,
    /// password reset, profile and "Log out", which `npx larakit install` sets up.
    /// `.auth(larakit::app_auth("/login"))` sends guests to the application's own sign-in page
    /// instead. Either way, a guest that `access` refuses goes to the sign-in page from the panel's
    /// pages, and the panel's JSON requests answer 401, so that the UI keeps an open form and asks them
    /// to sign in again in another tab; someone signed in whom `access` refuses gets 403. Without it,
    /// every visitor that `access` refuses gets 403.
    pub fn auth(mut self, sign_in: impl Into<SignIn>) -> Self {
        self.auth = Some(sign_in.into());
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

    /// Adds a widget to the end of the dashboard, after the widgets of [`Panel::dashboard`], which
    /// sets the whole list: call it first. `.discovered()` puts the widgets of `src/admin/widgets`
    /// on the dashboard this way.
    pub fn widget(mut self, widget: Widget) -> Self {
        self.dashboard.push(widget);
        self
    }

    /// Adds a page of its own to the menu, after the screens: a heading, buttons and widgets.
    pub fn page(mut self, page: Page) -> Self {
        self.pages.push(page);
        self
    }

    /// Orders the headings of the menu: `.menu_groups(["Dashboards", "User management"])`. The
    /// groups it doesn't list come after, in the order of their first entry. Entries without a
    /// group stay first.
    pub fn menu_groups(mut self, headings: impl IntoIterator<Item = &'static str>) -> Self {
        self.menu_groups = headings.into_iter().collect();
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
        if self.pages().is_none() && !self.plugin_alone {
            for (plugin, manifest) in self.plugins.iter().zip(&installed.manifests) {
                if plugin.no_password {
                    return Err(format!(
                        "larakit: plugin {}: it turns passwords off, which needs a panel with sign-in pages of its own",
                        manifest.id
                    ));
                }
            }
        }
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
        hooks::check_hooks(&self.hooks, &self.plugins, &self.icons, &installed)?;
        for path in [self.logo, self.logo_dark] {
            if !path.is_empty() && !bar::good_path(path) {
                return Err(format!(
                    "larakit: {path:?} must be a path on this site, such as /img/logo.svg"
                ));
            }
        }
        for page in self.plugins.iter().flat_map(|p| &p.pages) {
            bar::check_icon(&self.icons, page.icon)?;
        }
        self.check_menu_groups()?;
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
        for plugin in &self.plugins {
            for page in &plugin.pages {
                page.check_actions(&installed)?;
                for icon in page.icons() {
                    bar::check_icon(&self.icons, icon)?;
                }
            }
        }
        Ok(())
    }

    fn all_widgets(&self) -> Vec<Widget> {
        let more = self.plugins.iter().flat_map(|p| &p.widgets);
        self.dashboard.iter().chain(more).cloned().collect()
    }

    /// Refuses a heading of `menu_groups` that is empty, listed twice or under which nothing is,
    /// so that a typo doesn't pass unseen.
    fn check_menu_groups(&self) -> Result<(), String> {
        let screens = self.all_screens();
        let pages = self
            .pages
            .iter()
            .chain(self.plugins.iter().flat_map(|p| &p.pages));
        let used: HashSet<&str> = screens
            .iter()
            .map(|s| s.menu_group())
            .chain(pages.map(|p| p.group))
            .collect();
        for (i, heading) in self.menu_groups.iter().enumerate() {
            if heading.is_empty() {
                return Err("larakit: menu_groups lists an empty heading".into());
            }
            if self.menu_groups[..i].contains(heading) {
                return Err(format!("larakit: menu_groups lists {heading:?} twice"));
            }
            if !used.contains(heading) {
                return Err(format!(
                    "larakit: menu_groups lists {heading:?}, which no screen or page has as its group"
                ));
            }
        }
        Ok(())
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
        let passwords_off = self.passwords_off();
        app.instance(commands::Setup {
            login: self.login_path(),
            auth: self.pages().cloned(),
            passwords_off,
            gated: self.can.is_some(),
            roles: self.roles.is_some(),
            csp: self.csp.clone(),
            components: self
                .screens
                .iter()
                .flat_map(|s| s.components())
                .chain(self.parts.values().map(|c| (*c).to_owned()))
                .collect(),
            pages: self
                .pages
                .iter()
                .filter(|p| !p.component.is_empty())
                .map(|p| (p.component.to_owned(), format!("page {}", p.name)))
                .chain(self.screens.iter().flat_map(|s| {
                    s.own_pages()
                        .into_iter()
                        .map(|(page, c)| (c.to_owned(), format!("{page} page of {}", s.name())))
                }))
                .chain(
                    self.all_widgets()
                        .iter()
                        .chain(self.pages.iter().flat_map(|p| p.widgets.iter()))
                        .filter(|w| !w.component().is_empty())
                        .map(|w| (w.component().to_owned(), format!("widget {}", w.name))),
                )
                .collect(),
            plugins: self
                .plugins
                .iter()
                .filter_map(|p| p.manifest().ok())
                .filter(|m| !m.ui.is_empty())
                .map(|m| commands::PluginUi {
                    id: m.id,
                    name: m.name,
                    version: m.version,
                })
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
            page: self.path.as_str().into(),
            api: format!("{}/api/", self.path).into(),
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
        let auth_pages = self.pages().cloned().map(Arc::new);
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
        let hooks = Arc::new(self.all_hooks());
        // Larakit signs out of its own sign-in; the application's sign-out route is the application's.
        let (logout, gone) = (
            auth_pages.as_ref().map(|a| a.sign_out()),
            self.login_path().unwrap_or_else(|| "/".into()),
        );
        let logout_href = self.auth.as_ref().and_then(|a| a.logout_path(&self.path));
        let profile_href = format!("{}/profile", self.path);
        let (logo, logo_dark, icons) = (self.logo, self.logo_dark, self.icons.clone());
        let parts = json!(self.parts);
        let (layout, days) = (self.layout.clone(), self.dates);
        let menu_groups = self.menu_groups.clone();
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
        // Global, so that every answer of the panel has them, whoever drew it: see SecurityHeaders. Appended, so
        // inside the framework's own security headers, whose x-frame-options: SAMEORIGIN would otherwise come first.
        app.middleware().append(headers::SecurityHeaders {
            path: self.path.as_str().into(),
            login: self.pages().map(|a| a.login_path(&self.path).into()),
            csp: self.csp.as_str().into(),
        });
        let (auth_locale, auth_theme, auth_name) = (locale.clone(), theme.clone(), name.clone());
        let auth_plugins = hooks::guest_plugins(&manifests);
        app.routing().web(move |route| {
            if let Some(pages) = &auth_pages {
                auth_routes(route, pages, &path, AuthLook {
                    name: auth_name.clone(),
                    theme: serde_json::to_value(&auth_theme).unwrap_or_default(),
                    logo,
                    logo_dark,
                    locale: auth_locale.clone(),
                    hooks: hooks.clone(),
                    icons: icons.clone(),
                    plugins: auth_plugins,
                }, passwords_off);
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
                action::action_routes(
                    route,
                    &format!("{path}/api/topbar/actions/{{action}}"),
                    move |Params((name, _)): Params<(String, Option<String>)>, request: Request| {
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
                        }
                    },
                );
                let hook_map = hooks.clone();
                let hook_gate = gate.clone();
                action::action_routes(
                    route,
                    &format!("{path}/api/hooks/actions/{{action}}"),
                    move |Params((name, _)): Params<(String, Option<String>)>, request: Request| {
                        let hooks = hook_map.clone();
                        let gate = hook_gate.clone();
                        async move {
                            hooks::execute_hook_action(&hooks, &gate, &name, request).await
                        }
                    },
                );
                let (name, theme, layout, all) = (name.clone(), theme.clone(), layout.clone(), screens.clone());
                let listed = own.clone();
                let plugin_pages = pages.clone();
                let plugin_page_actions = pages.clone();
                let logout_href = logout_href.clone();
                let profile_href = profile_href.clone();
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
                            // ui is for the Inertia pages' larakit prop only: GET {p}/api/panel leaves it out.
                            let mut entry = json!({
                                "id": m.id, "name": m.name, "version": m.version,
                                "ui": !m.ui.is_empty(),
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
                        "userMenu": profile.then(|| json!({ "label": messages.get("auth.profile").cloned().unwrap_or_else(|| "Profile".into()), "href": profile_href, "icon": "user" })).into_iter().chain(Link::define(&user_menu, &request)).chain(logout_href.iter().map(|href| json!({ "label": logout_label, "href": href, "icon": "logout", "post": true }))).collect::<Vec<_>>(), "links": Link::define(&links, &request),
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
                    if !menu_groups.is_empty() {
                        body["menuGroups"] = json!(menu_groups);
                    }
                    if !bar_actions.is_empty() {
                        body["topbarActions"] = serde_json::Value::Array(bar_actions);
                    }
                    if let Some(mode) = mode::visitor_mode(&request) {
                        body["mode"] = json!(mode);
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
                    async move {
                        let mut body = panel(request).await?;
                        for plugin in body["plugins"].as_array_mut().into_iter().flatten() {
                            plugin.as_object_mut().map(|p| p.remove("ui"));
                        }
                        // menuGroups only orders the Inertia pages' menu: the panel's JSON leaves it out.
                        body.as_object_mut().map(|b| b.remove("menuGroups"));
                        Ok::<_, laravel::Error>(Json(body))
                    }
                });
                if let Some(pages) = auth_pages.as_ref().filter(|a| !a.no_profile) {
                    profile_routes(route, pages, &path, passwords_off);
                }
                for screen in &screens {
                    screen.clone().routes(route, &path);
                }
                for page in own.iter() {
                    page.routes(route, &path);
                }
                // A plugin's page runs its buttons and calls at {p}/api/{plugin}/{page}/actions/{name}.
                for (id, page) in &plugin_page_actions {
                    page.action_routes(route, &format!("{path}/api/{id}/{}", page.name));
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
    /// Where guests sign in: the panel's own sign-in page, the application's, or nowhere.
    fn login_path(&self) -> Option<String> {
        self.auth.as_ref().map(|a| a.login_path(&self.path))
    }

    /// The items at each render hook: the panel's, then each plugin's in the order of the plugins.
    fn all_hooks(&self) -> BTreeMap<&'static str, Vec<HookItem>> {
        let mut all = self.hooks.clone();
        for (hook, items) in self.plugins.iter().flat_map(|p| &p.hooks) {
            all.entry(hook).or_default().extend(items.iter().cloned());
        }
        all
    }

    /// Whether a plugin turned passwords off for the panel.
    fn passwords_off(&self) -> bool {
        self.plugins.iter().any(|p| p.no_password)
    }

    /// Larakit's own sign-in pages, if the panel has them.
    fn pages(&self) -> Option<&AuthPages> {
        self.auth.as_ref().and_then(auth::SignIn::pages)
    }
}

/// How the pages of a guest look, and what render hooks add around the form of the sign-in page.
#[derive(Clone)]
struct AuthLook {
    name: String,
    theme: serde_json::Value,
    logo: &'static str,
    logo_dark: &'static str,
    locale: locale::LocaleConfig,
    hooks: Arc<BTreeMap<&'static str, Vec<HookItem>>>,
    icons: bar::Icons,
    /// The plugins that draw there, an array.
    plugins: serde_json::Value,
}

/// The pages of a guest: signing in, and the forms of a forgotten password.
fn auth_routes(
    route: &mut laravel::routing::Router,
    pages: &Arc<AuthPages>,
    path: &str,
    look: AuthLook,
    passwords_off: bool,
) {
    let login = pages.login_path(path);
    let look = Arc::new(look);
    let speak = auth::Speak(look.locale.clone());
    let path = path.to_owned();
    route.middleware(speak).group(|route| {
        let reset = !pages.no_reset && !passwords_off;
        let info = {
            let (look, home, login) = (look.clone(), path.clone(), login.clone());
            Arc::new(move |kind: &str, request: &Request| {
                let (locale, _, dir, messages) = look.locale.resolve(Some(request));
                let mut info = json!({
                    "protocol": 1, "name": look.name, "logo": look.logo, "logoDark": look.logo_dark,
                    "theme": look.theme, "locale": locale, "dir": dir, "messages": messages,
                    "login": login, "home": home, "reset": reset,
                });
                if passwords_off {
                    info["passwords"] = json!(false);
                }
                if let Some(mode) = crate::mode::visitor_mode(request) {
                    info["mode"] = json!(mode);
                }
                if kind != "login" {
                    return info;
                }
                let (hooks, icons) = hooks::define_guest_hooks(&look.hooks, &look.icons, request);
                if !hooks.is_empty() {
                    info["hooks"] = hooks.into();
                }
                if !icons.is_empty() {
                    info["icons"] = icons.into();
                }
                if look.plugins.as_array().is_some_and(|p| !p.is_empty()) {
                    info["plugins"] = look.plugins.clone();
                }
                info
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
                    inertia_pages::auth_page(kind, info(kind, &request), &request)
                        .with_header("cache-control", "no-store")
                }
            }
        };
        route.get(&login, page("login"));
        // The form, sent before the scripts run.
        route.post(&login, inertia_pages::early_form);
        if passwords_off {
            if !pages.no_reset {
                // An old link, such as one in an email, still leads somewhere. The session doesn't keep its address, so
                // that nobody goes back to it once they are signed in.
                for old in ["forgot-password", "reset-password/{token}"] {
                    let login = login.clone();
                    route.get(&format!("{path}/{old}"), move |_: Request| {
                        let login = login.clone();
                        async move { laravel::http::Redirect::to(&login).into_response() }
                    });
                }
            }
            return;
        }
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
            route.post(
                &format!("{path}/forgot-password"),
                inertia_pages::early_form,
            );
            route.get(&format!("{path}/reset-password/{{token}}"), page("reset"));
            route.post(
                &format!("{path}/reset-password/{{token}}"),
                inertia_pages::early_form,
            );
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
fn profile_routes(
    route: &mut laravel::routing::Router,
    pages: &Arc<AuthPages>,
    path: &str,
    passwords_off: bool,
) {
    let shows = pages.clone();
    route.get(&format!("{path}/api/profile"), move |request: Request| {
        let pages = shows.clone();
        async move { pages.profile(request, passwords_off).await.map(Json) }
    });
    let saves = pages.clone();
    route.post(&format!("{path}/api/profile"), move |request: Request| {
        let pages = saves.clone();
        async move { pages.save_profile(request).await.map(Json) }
    });
    if passwords_off {
        return;
    }
    let changes = pages.clone();
    route.post(
        &format!("{path}/api/profile/password"),
        move |request: Request| {
            let pages = changes.clone();
            async move { pages.save_password(request).await }
        },
    );
}
