//! Named server actions on a model. This module knows nothing about panels or
//! HTML, so other front ends can use it too.
use std::{future::Future, pin::Pin, sync::Arc};

use laravel::http::Request;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
type Run<M> = Arc<dyn Fn(M) -> BoxFuture<laravel::Result<String>> + Send + Sync>;
type Check<M> = Arc<dyn Fn(&Request, &M) -> bool + Send + Sync>;
pub(crate) type Asked<M> =
    Arc<dyn Fn(M, Request) -> BoxFuture<laravel::Result<String>> + Send + Sync>;
pub(crate) type Define = Arc<dyn Fn(&Request) -> serde_json::Value + Send + Sync>;

/// A named operation on one model.
pub struct Action<M> {
    pub name: &'static str,
    pub label: &'static str,
    pub confirm: &'static str,
    pub danger: bool,
    pub icon: &'static str,
    authorize: Option<Check<M>>,
    run: Run<M>,
    pub(crate) auto: bool,
    /// The form that the user fills in first, and the field types it uses.
    pub(crate) form: Option<(Define, Vec<&'static str>, Asked<M>)>,
}

impl<M: 'static> Action<M> {
    pub fn new<F, Fut>(name: &'static str, label: &'static str, run: F) -> Self
    where
        F: Fn(M) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<String>> + Send + 'static,
    {
        Self {
            name,
            label,
            confirm: "",
            danger: false,
            icon: "",
            authorize: None,
            run: Arc::new(move |m| Box::pin(run(m))),
            auto: false,
            form: None,
        }
    }

    /// Asks a question before running.
    pub fn confirm(mut self, question: &'static str) -> Self {
        self.confirm = question;
        self
    }

    /// The picture on the button.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = name;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Decides whether the action may run on a model. The default allows it.
    pub fn authorize(
        mut self,
        check: impl Fn(&Request, &M) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.authorize = Some(Arc::new(check));
        self
    }

    pub fn allowed(&self, request: &Request, model: &M) -> bool {
        self.authorize
            .as_ref()
            .is_none_or(|check| check(request, model))
    }
}

type RunBulk<M> = Arc<dyn Fn(Vec<M>) -> BoxFuture<laravel::Result<String>> + Send + Sync>;

/// A named operation on several models.
pub struct Bulk<M> {
    pub name: &'static str,
    pub label: &'static str,
    pub confirm: &'static str,
    pub danger: bool,
    pub icon: &'static str,
    authorize: Option<Check<M>>,
    run: RunBulk<M>,
    pub(crate) auto: bool,
}

impl<M: 'static> Bulk<M> {
    /// `run` gets only models that it may run on.
    pub fn new<F, Fut>(name: &'static str, label: &'static str, run: F) -> Self
    where
        F: Fn(Vec<M>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<String>> + Send + 'static,
    {
        Self {
            name,
            label,
            confirm: "",
            danger: false,
            icon: "",
            authorize: None,
            run: Arc::new(move |items| Box::pin(run(items))),
            auto: false,
        }
    }

    /// Asks a question before running.
    pub fn confirm(mut self, question: &'static str) -> Self {
        self.confirm = question;
        self
    }

    /// The picture on the button.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = name;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Decides for each model whether the action may run on it. The others are skipped.
    pub fn authorize(
        mut self,
        check: impl Fn(&Request, &M) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.authorize = Some(Arc::new(check));
        self
    }

    pub fn allowed(&self, request: &Request, model: &M) -> bool {
        self.authorize
            .as_ref()
            .is_none_or(|check| check(request, model))
    }

    /// Does the work. The caller has checked that it is allowed for every item.
    pub async fn run(&self, items: Vec<M>) -> laravel::Result<String> {
        (self.run)(items).await
    }
}

/// Finds the action by name, checks it, and runs it: 404 when there is none, 403 when refused.
pub async fn execute<M: 'static>(
    actions: &[Action<M>],
    name: &str,
    request: Request,
    model: M,
) -> laravel::Result<String> {
    let Some(action) = actions.iter().find(|a| a.name == name) else {
        return Err(laravel::abort(404));
    };
    if !action.allowed(&request, &model) {
        return Err(laravel::abort(403));
    }
    match &action.form {
        Some((_, _, asked)) => asked(model, request).await,
        None => (action.run)(model).await,
    }
}
