use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use laravel::container::Registrar;
use laravel::embed::Embedded;
use laravel::routing::Router;
use serde::Deserialize;

use crate::dashboard::Widget;
use crate::page::Page;
use crate::resource::Screen;
use crate::theme::Tokens;

type Routes = Arc<dyn Fn(&mut Router, &str) + Send + Sync>;
type Boot = Arc<dyn Fn(&mut Registrar) + Send + Sync>;

/// Adds to a panel.
///
/// A plugin is a Rust crate and, when it draws anything in the browser, an npm package that `larakit.json` names
/// with `npm`. The application installs both and passes the npm package to `larakit({ plugins })` in `app.tsx`.
///
/// A plugin is ordinary code: it can do whatever the application can. Install only
/// plugins you trust. The permissions in a manifest inform people, they don't limit code.
#[derive(Clone)]
pub struct Plugin {
    source: &'static str,
    pub(crate) files: Option<Embedded>,
    pub(crate) screens: Vec<Arc<dyn Screen>>,
    pub(crate) widgets: Vec<Widget>,
    pub(crate) pages: Vec<Page>,
    presets: BTreeMap<&'static str, Preset>,
    pub(crate) routes: Option<Routes>,
    pub(crate) boot: Option<Boot>,
}

/// A starting look that a plugin brings.
#[derive(Clone, Debug, Default)]
pub struct Preset {
    pub tokens: Tokens,
    pub light: Tokens,
    pub dark: Tokens,
}

#[derive(Clone, Deserialize)]
pub(crate) struct Manifest {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    protocol: u32,
    #[serde(default)]
    languages: Vec<String>,
    #[serde(default)]
    pub npm: String,
    #[serde(default)]
    pub script: String,
    #[serde(default)]
    pub style: String,
    #[serde(default)]
    columns: Vec<String>,
    #[serde(default)]
    fields: Vec<String>,
    #[serde(default)]
    widgets: Vec<String>,
    #[serde(default)]
    pages: Vec<String>,
    #[serde(default)]
    pub bars: Vec<String>,
    #[serde(default)]
    pub replaces: Vec<String>,
    #[serde(default)]
    pub hooks: Vec<String>,
}

pub(crate) fn segment(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A name that npm takes for a new package: lowercase, with or without a scope.
fn npm_name(s: &str) -> bool {
    let name_ok = |n: &str| {
        n.chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && n.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '~' | '-')
            })
    };
    s.len() <= 214
        && match s.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(scope, name)| name_ok(scope) && name_ok(name)),
            None => name_ok(s),
        }
}

fn file_name(s: &str) -> bool {
    !s.starts_with('.')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

impl Plugin {
    /// `manifest` is the plugin's `larakit.json`, see `protocol/plugin.schema.json`.
    pub fn new(manifest: &'static str) -> Self {
        Self {
            source: manifest,
            files: None,
            screens: Vec::new(),
            widgets: Vec::new(),
            pages: Vec::new(),
            presets: BTreeMap::new(),
            routes: None,
            boot: None,
        }
    }

    /// Sets the directory with the script and style that the manifest names for the embedded UI. A plugin that
    /// draws with its npm package needs none.
    pub fn files(mut self, files: Embedded) -> Self {
        self.files = Some(files);
        self
    }

    pub fn screen(mut self, screen: impl Screen) -> Self {
        self.screens.push(Arc::new(screen));
        self
    }

    pub fn widget(mut self, widget: Widget) -> Self {
        self.widgets.push(widget);
        self
    }

    /// Adds a page to the menu, after the screens.
    pub fn page(mut self, page: Page) -> Self {
        self.pages.push(page);
        self
    }

    /// Adds a look. The panel uses it as `id/name`.
    pub fn preset(mut self, name: &'static str, preset: Preset) -> Self {
        self.presets.insert(name, preset);
        self
    }

    /// Adds requests, which only people allowed in the panel can make. Their paths must start
    /// with the prefix, which is `{panel}/api/plugins/{id}`. Paths below `{prefix}/pages` are Larakit's.
    pub fn routes(mut self, routes: impl Fn(&mut Router, &str) + Send + Sync + 'static) -> Self {
        self.routes = Some(Arc::new(routes));
        self
    }

    /// Adds anything else to the application, such as migrations or jobs.
    pub fn boot(mut self, boot: impl Fn(&mut Registrar) + Send + Sync + 'static) -> Self {
        self.boot = Some(Arc::new(boot));
        self
    }

    /// Checks the plugin in a panel of its own, with every look it brings. Call it in a test.
    pub fn check(&self) -> Result<(), String> {
        let id = self.manifest()?.id;
        let panel = || crate::Panel::new("Check", "/admin", |_| false).plugin(self.clone());
        panel().check()?;
        for name in self.presets.keys() {
            let theme = crate::Theme {
                preset: format!("{id}/{name}"),
                ..Default::default()
            };
            panel().theme(theme).check()?;
        }
        Ok(())
    }

    pub(crate) fn manifest(&self) -> Result<Manifest, String> {
        let m: Manifest = serde_json::from_str(self.source)
            .map_err(|e| format!("larakit: a plugin's larakit.json can't be read: {e}"))?;
        if !segment(&m.id) {
            return Err(format!(
                "larakit: plugin id {:?} must be lowercase letters, digits and dashes",
                m.id
            ));
        }
        let fail = |problem: String| Err(format!("larakit: plugin {}: {problem}", m.id));
        if m.name.is_empty() || m.version.is_empty() {
            return fail("larakit.json needs a name and a version".into());
        }
        if m.protocol != 1 {
            return fail(format!(
                "it is made for protocol {}, this panel uses protocol 1",
                m.protocol
            ));
        }
        if !m.languages.iter().any(|l| l == "rust") {
            return fail("larakit.json does not list rust as a language".into());
        }
        for file in [&m.script, &m.style] {
            if file.is_empty() {
                continue;
            }
            if !file_name(file) {
                return fail(format!("{file:?} is not a file name"));
            }
            match &self.files {
                None => return fail(format!("larakit.json names {file}, but files is not set")),
                Some(files) if files.get(file).is_none() => {
                    return fail(format!("the file {file} is missing"));
                }
                Some(_) => {}
            }
        }
        if !m.npm.is_empty() && !npm_name(&m.npm) {
            return fail(format!(
                "{:?} is not an npm package name, such as @larakit/plugin-stars",
                m.npm
            ));
        }
        // What the plugin draws comes with its npm package (or, until the embedded UI goes, its script).
        let drawn = !m.npm.is_empty() || !m.script.is_empty();
        let components: Vec<&String> = m
            .columns
            .iter()
            .chain(&m.fields)
            .chain(&m.widgets)
            .chain(&m.pages)
            .chain(&m.bars)
            .collect();
        if !components.is_empty() && !drawn {
            return fail(
                "larakit.json has columns, fields, widgets, pages or bars, but no npm package"
                    .into(),
            );
        }
        if !m.replaces.is_empty() && !drawn {
            return fail("larakit.json replaces parts, but has no npm package".into());
        }
        for (i, part) in m.replaces.iter().enumerate() {
            if !crate::PARTS.contains(&part.as_str()) {
                return fail(format!("{part:?} is not a part that can be replaced"));
            }
            if m.replaces[..i].contains(part) {
                return fail(format!("it replaces {part} twice"));
            }
        }
        if !m.hooks.is_empty() && !drawn {
            return fail("larakit.json has hooks, but no npm package".into());
        }
        for (i, hook) in m.hooks.iter().enumerate() {
            if !crate::hooks::HOOKS.contains(&hook.as_str()) {
                return fail(format!("{hook:?} is not a render hook"));
            }
            if m.hooks[..i].contains(hook) {
                return fail(format!("it registers hook {hook} twice"));
            }
        }
        for name in components {
            if !segment(name) {
                return fail(format!(
                    "{name:?} must be lowercase letters, digits and dashes"
                ));
            }
        }
        for (i, page) in self.pages.iter().enumerate() {
            let name = page.name;
            if !m.pages.iter().any(|p| p == name) {
                return fail(format!("larakit.json does not list the page {name:?}"));
            }
            if page.label.is_empty() || self.pages[..i].iter().any(|p| p.name == name) {
                return fail(format!("the page {name} has no label or is used twice"));
            }
            if page.load.is_none() {
                return fail(format!("the page {name} has no load"));
            }
            if !page.widgets.is_empty() || !page.actions.is_empty() || page.form.is_some() {
                return fail(format!(
                    "the page {name} has widgets, actions or a form, which are for a page of the panel"
                ));
            }
        }
        for name in self.presets.keys() {
            if !segment(name) {
                return fail(format!(
                    "preset {name:?} must be lowercase letters, digits and dashes"
                ));
            }
        }
        Ok(m)
    }
}

/// What a panel's plugins bring.
#[derive(Default)]
pub(crate) struct Installed {
    pub manifests: Vec<Manifest>,
    /// Such as `column stars/stars`.
    types: BTreeSet<String>,
    pub presets: BTreeMap<String, Preset>,
    /// Takes every type, for checks whose types the panel checks itself.
    any: bool,
}

impl Installed {
    /// Takes every type: the panel checks them on its own.
    pub fn any() -> Self {
        Self {
            any: true,
            ..Self::default()
        }
    }

    pub fn new(plugins: &[Plugin]) -> Result<Self, String> {
        let mut all = Self::default();
        for plugin in plugins {
            let m = plugin.manifest()?;
            if all.manifests.iter().any(|other| other.id == m.id) {
                return Err(format!("larakit: plugin {} is installed twice", m.id));
            }
            // Plugins may replace the same part: the application's larakit({ plugins }) says which one draws it.
            for (place, names) in [
                ("column", &m.columns),
                ("field", &m.fields),
                ("widget", &m.widgets),
            ] {
                for name in names {
                    all.types.insert(format!("{place} {}/{name}", m.id));
                }
            }
            for (name, preset) in &plugin.presets {
                all.presets
                    .insert(format!("{}/{name}", m.id), preset.clone());
            }
            all.manifests.push(m);
        }
        Ok(all)
    }

    pub fn check(&self, place: &str, kind: &str) -> Result<(), String> {
        let built_in: &[&str] = match place {
            "column" => &["text", "badge", "boolean", "image", "color"],
            "field" => crate::resource::FIELD_TYPES,
            _ => &[
                "stats", "bar", "line", "column", "doughnut", "pie", "area", "list",
            ],
        };
        if self.any || built_in.contains(&kind) || self.types.contains(&format!("{place} {kind}")) {
            return Ok(());
        }
        if !kind
            .split_once('/')
            .is_some_and(|(id, name)| segment(id) && segment(name))
        {
            return Err(format!(
                "larakit: the {place} type {kind:?} must look like plugin/name"
            ));
        }
        Err(format!(
            "larakit: no installed plugin has the {place} type {kind:?}"
        ))
    }
}
