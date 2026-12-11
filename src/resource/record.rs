//! Pages of each record, such as its history: `/admin/posts/7/history`.

use std::any::Any;
use std::sync::Arc;

use laravel::http::{Json, Request};
use laravel::model::Model;
use laravel::routing::{Params, Router};
use serde_json::Value;

use super::Resource;
use crate::page::Page;
use crate::permission::Gate;
use crate::plugin::{Installed, segment};

tokio::task_local! {
    static RECORD: Arc<dyn Any + Send + Sync>;
}

/// The record whose page is open, for the widgets and buttons of a page in
/// [`Resource::record_pages`]. Anywhere else it is a 404.
pub fn record<M: Clone + 'static>() -> laravel::Result<M> {
    RECORD
        .try_with(|m| m.downcast_ref::<M>().cloned())
        .ok()
        .flatten()
        .ok_or_else(|| laravel::abort(404))
}

impl<M: Model + Clone + Send + Sync + 'static> Resource<M> {
    /// Gives each record pages of its own, such as its history: `/admin/posts/7/history`.
    /// [`Page::new`] creates them, with widgets and buttons, which read the record with
    /// [`record`](crate::record). They are in the ⋮ menu of each row. Their permissions are
    /// `{screen}.page.{name}` and `{screen}.page.{name}.action.{action}`.
    pub fn record_pages(mut self, pages: impl IntoIterator<Item = Page>) -> Self {
        self.record_pages = pages.into_iter().collect();
        self
    }
}

impl<M: Model> Resource<M> {
    /// The record pages, with the panel's permission check once the screen has it.
    pub(crate) fn bound_record_pages(&self) -> Arc<Vec<Page>> {
        match self.bound_pages.get() {
            Some(pages) => pages.clone(),
            None => Arc::new(self.record_pages.clone()),
        }
    }

    pub(crate) fn check_pages(&self) -> Result<(), String> {
        for (i, p) in self.record_pages.iter().enumerate() {
            let taken = self.record_pages[..i].iter().any(|q| q.name == p.name);
            if !segment(p.name) || p.name == "edit" || p.name == "new" || taken {
                return Err(format!(
                    "larakit: a record page of {} needs a unique name of lowercase letters, digits and dashes, other than edit and new",
                    self.name
                ));
            }
            if p.form.is_some() {
                return Err(format!(
                    "larakit: the record page {} of {} has a form, which only a page of the panel has",
                    p.name, self.name
                ));
            }
            if !p.component.is_empty() {
                return Err(format!(
                    "larakit: the record page {} of {} has a component, which only a page of the panel has",
                    p.name, self.name
                ));
            }
            // The panel checks the types of the components with the screen's.
            p.check(&Installed::any())?;
        }
        Ok(())
    }

    pub(crate) fn bind_pages(&self, gate: Gate) {
        let mut pages = self.record_pages.clone();
        for p in &mut pages {
            p.bind_as(gate.clone(), format!("{}.page.{}", self.name, p.name));
        }
        let _ = self.bound_pages.set(Arc::new(pages));
    }

    pub(crate) fn define_pages(&self, request: &Request) -> Value {
        let pages = self.bound_record_pages();
        let shown = pages.iter().filter(|p| p.allowed(request));
        Value::Array(shown.map(|p| p.define(request)).collect())
    }

    pub(crate) fn route_pages(self: &Arc<Self>, route: &mut Router, base: &str) {
        let s = self.clone();
        route.get(
            &format!("{base}/{{id}}/pages/{{page}}/widgets/{{widget}}"),
            move |Params((id, page, widget)): Params<(String, String, String)>,
                  request: Request| {
                let s = s.clone();
                async move {
                    let (page, m) = s.on_record(&id, &page, &request).await?;
                    let data = RECORD.scope(m, page.widget(&widget, &request)).await?;
                    Ok::<_, laravel::Error>(Json(data))
                }
            },
        );
        let s = self.clone();
        crate::action::action_routes(
            route,
            &format!("{base}/{{id}}/pages/{{page}}/actions/{{action}}"),
            move |Params((id, page, action, _)): Params<(
                String,
                String,
                String,
                Option<String>,
            )>,
                  request: Request| {
                let s = s.clone();
                async move {
                    let (page, m) = s.on_record(&id, &page, &request).await?;
                    RECORD.scope(m, page.act(&action, request)).await
                }
            },
        );
    }

    /// The page and the record of an address, as long as the visitor may see both.
    async fn on_record(
        &self,
        id: &str,
        name: &str,
        request: &Request,
    ) -> laravel::Result<(Page, Arc<dyn Any + Send + Sync>)> {
        self.seen(request)?;
        let Some(page) = self
            .bound_record_pages()
            .iter()
            .find(|p| p.name == name)
            .cloned()
        else {
            return Err(laravel::abort(404));
        };
        if !page.allowed(request) {
            return Err(laravel::abort(403));
        }
        let m = self.found(request, id).await?;
        Ok((page, Arc::new(m)))
    }
}
