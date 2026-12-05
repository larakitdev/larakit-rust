use std::sync::Arc;

use laravel::db::Builder;
use laravel::model::Model;
use serde_json::{Value, json};

use crate::column::TONES;

pub(crate) type TabQuery<M> = Arc<dyn Fn(Builder<M>) -> Builder<M> + Send + Sync>;
pub(crate) type TabFilter<R> = Arc<dyn Fn(&R) -> bool + Send + Sync>;

/// A preset view tab above a table, such as "All", "Published", or "Drafts".
pub struct Tab<M> {
    pub(crate) name: &'static str,
    pub(crate) label: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) color: &'static str,
    pub(crate) default: bool,
    pub(crate) query: Option<TabQuery<M>>,
    pub(crate) row_filter: Option<TabFilter<M>>,
}

impl<M> Tab<M> {
    /// Creates a tab with URL key `name` and display `label`.
    pub fn new(name: &'static str, label: &'static str) -> Self {
        Self {
            name,
            label,
            icon: "",
            color: "",
            default: false,
            query: None,
            row_filter: None,
        }
    }

    /// Icon shown beside the tab label.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = name;
        self
    }

    /// Color tone of the tab badge/indicator.
    pub fn color(mut self, tone: &'static str) -> Self {
        self.color = tone;
        self
    }

    /// Marks this tab as active when no `?tab=` query parameter is provided.
    pub fn default(mut self) -> Self {
        self.default = true;
        self
    }

    /// Filters rows in memory for [`DataResource`](crate::DataResource).
    pub fn filter(mut self, filter: impl Fn(&M) -> bool + Send + Sync + 'static) -> Self {
        self.row_filter = Some(Arc::new(filter));
        self
    }

    pub(crate) fn check(&self, screen: &str) -> Result<(), String> {
        if self.name.is_empty() || self.label.is_empty() {
            return Err(format!(
                "larakit: tab {:?} of {screen} needs a name and a label",
                self.name
            ));
        }
        if !self.color.is_empty() && !TONES.contains(&self.color) {
            return Err(format!(
                "larakit: tab {:?} of {screen} has no color {:?}",
                self.name, self.color
            ));
        }
        Ok(())
    }

    pub(crate) fn define(&self) -> Value {
        let mut v = json!({ "name": self.name, "label": self.label });
        if !self.icon.is_empty() {
            v["icon"] = json!(self.icon);
        }
        if !self.color.is_empty() {
            v["color"] = json!(self.color);
        }
        if self.default {
            v["default"] = json!(true);
        }
        v
    }
}

impl<M: Model> Tab<M> {
    /// Narrows the database query when this tab is active.
    pub fn query(
        mut self,
        query: impl Fn(Builder<M>) -> Builder<M> + Send + Sync + 'static,
    ) -> Self {
        self.query = Some(Arc::new(query));
        self
    }
}
