use std::collections::BTreeMap;

use serde::Serialize;

use crate::plugin::Preset;

/// Part of the protocol: see `protocol/theme.json`.
pub const PRESETS: &[&str] = &[
    "ink", "petrol", "cobalt", "savanna", "ocean", "forest", "mono", "contrast",
];
pub const TOKENS: &[&str] = &[
    "bg",
    "surface",
    "surface-2",
    "text",
    "muted",
    "border",
    "ring",
    "shadow",
    "primary",
    "on-primary",
    "accent",
    "on-accent",
    "info",
    "success",
    "warning",
    "danger",
    "sidebar-bg",
    "sidebar-text",
    "sidebar-border",
    "topbar-bg",
    "topbar-border",
    "chart",
    "chart-2",
    "chart-3",
    "chart-4",
    "radius",
    "btn-radius",
    "input-radius",
    "card-radius",
    "badge-radius",
    "font",
    "font-mono",
    "space",
];

pub type Tokens = BTreeMap<String, String>;

/// How a panel looks. Every part is optional.
#[derive(Clone, Debug, Serialize)]
pub struct Theme {
    pub preset: String,
    /// `system`, `light` or `dark`.
    pub mode: String,
    /// Override the preset in both modes.
    pub tokens: Tokens,
    pub light: Tokens,
    pub dark: Tokens,
    /// Loaded after Larakit's own styles.
    pub stylesheets: Vec<String>,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            preset: PRESETS[0].into(),
            mode: "system".into(),
            tokens: Tokens::new(),
            light: Tokens::new(),
            dark: Tokens::new(),
            stylesheets: Vec::new(),
        }
    }
}

impl Theme {
    /// Checks the theme. The order is preset, tokens, then light or dark, so a plugin's
    /// preset is spelled out per mode.
    pub(crate) fn resolve(&self, presets: &BTreeMap<String, Preset>) -> Result<Self, String> {
        let mut theme = self.clone();
        if let Some(preset) = presets.get(&self.preset) {
            let merge = |mode: &Tokens, own: &Tokens| -> Tokens {
                let parts = [&preset.tokens, mode, &self.tokens, own];
                parts
                    .into_iter()
                    .flatten()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            };
            theme.light = merge(&preset.light, &self.light);
            theme.dark = merge(&preset.dark, &self.dark);
            theme.check(true)?;
        } else {
            theme.check(false)?;
        }
        Ok(theme)
    }

    fn check(&self, found: bool) -> Result<(), String> {
        if !found && !PRESETS.contains(&self.preset.as_str()) {
            return Err(format!("larakit: unknown theme preset {:?}", self.preset));
        }
        if !["system", "light", "dark"].contains(&self.mode.as_str()) {
            return Err(format!("larakit: unknown theme mode {:?}", self.mode));
        }
        for (key, value) in self.tokens.iter().chain(&self.light).chain(&self.dark) {
            if !TOKENS.contains(&key.as_str()) {
                return Err(format!("larakit: unknown theme token {key:?}"));
            }
            if value.contains([';', '{', '}', '<', '>']) || value.to_lowercase().contains("url(") {
                return Err(format!("larakit: theme token {key:?} has an invalid value"));
            }
        }
        for sheet in &self.stylesheets {
            let rest = sheet.strip_prefix('/').unwrap_or("");
            if rest.is_empty() || rest.starts_with(['/', '\\']) {
                return Err(format!(
                    "larakit: stylesheet {sheet:?} must be a path on this site, such as /css/panel.css"
                ));
            }
        }
        Ok(())
    }
}
